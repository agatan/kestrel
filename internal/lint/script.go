package lint

// Script rules: JavaScript modules with an ESLint-like visitor API, run by an embedded
// JavaScript engine; the port of script/mod.rs. See docs/CUSTOM_RULES.md.
//
//	export default {
//	  id: "NoSleep",
//	  description: "Thread.sleep blocks the thread",
//	  requiresTypes: true,
//	  aliases: ["SleepCall"], // optional: active, severity, aliases (more @Suppress names)
//	  visit: {
//	    CALL_EXPRESSION(node, ctx) {
//	      if (ctx.semantic.call(node)?.fqName === "java.lang.Thread.sleep") ctx.report(node, "...");
//	    },
//	  },
//	};
//
// The Rust kestrel embeds QuickJS; the Go port embeds goja (pure Go), which has no ES modules, so
// every module is rewritten to a factory function and imports are resolved by kestrel
// (script_modules.go).
// No engine exists unless scripts are configured: loading the rules creates the first runtime.
//
// Execution: Go filters nodes by kind with the kind index and calls JS once per subscribed kind
// and file with the node ids (__dispatch), so files without matching nodes never enter JS.
// Nodes, types and symbols are lazy handles (ids) whose properties call back into Go. Engines
// are pooled per loaded script set (a goja runtime is single-threaded); scripts are compiled
// once per engine. A script error aborts the run with the script's message and stack (it is
// never dropped silently).

import (
	_ "embed"
	"errors"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"
	"unicode/utf8"
	"unsafe"

	"github.com/dop251/goja"

	"github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// The script rule API on top of the native bridge __k (a copy of crates/kestrel_lint's
// script/prelude.js).
//
//go:embed script/prelude.js
var scriptPrelude string

// Node and ctx helpers on top of the prelude (string literals, arguments, declarations,
// ctx.option).
//
//go:embed script/node_helpers.js
var scriptNodeHelpers string

// scriptPreludeGo installs a file's tree from array buffers (the Rust kestrel passes typed arrays
// directly).
const scriptPreludeGo = `
globalThis.__setTreeBuffers = function (kinds, parents, subtreeEnds, starts, starts16, len, len16) {
  __setTree(new Uint16Array(kinds), new Int32Array(parents), new Uint32Array(subtreeEnds), new Uint32Array(starts), new Uint32Array(starts16), len, len16);
};
`

// scriptSet are the loaded scripts of one rules file (or --rules argument), shared by all their
// rules.
type scriptSet struct {
	// modules are the rule scripts and the modules they import, compiled once (script_modules.go).
	modules []*scriptModule
	// rules are the indices of the rule modules (the scripts with a default export).
	rules []int
	// twoPhase: the rule of rules[i] is a two-phase rule (`collect` and `finish` instead of
	// `visit`).
	twoPhase []bool
	// timeout bounds each evaluation and dispatch (vm.Interrupt): a script that does not end
	// is an error, not a hung run.
	timeout time.Duration
}

// defaultScriptTimeout bounds one evaluation or dispatch of a script (KESTREL_SCRIPT_TIMEOUT, a Go
// duration, overrides it).
const defaultScriptTimeout = 30 * time.Second

func scriptTimeout() (time.Duration, error) {
	v := os.Getenv("KESTREL_SCRIPT_TIMEOUT")
	if v == "" {
		return defaultScriptTimeout, nil
	}
	d, err := time.ParseDuration(v)
	if err != nil || d <= 0 {
		return 0, fmt.Errorf("KESTREL_SCRIPT_TIMEOUT=%q: not a positive duration", v)
	}
	return d, nil
}

// scriptPreludeProgram is the prelude, compiled once.
var scriptPreludeProgram = sync.OnceValues(func() (*goja.Program, error) {
	return goja.Compile("prelude.js", scriptPrelude+scriptNodeHelpers+scriptPreludeGo, true)
})

// guarded runs f with the set's timeout on vm: an endless script is interrupted.
// JavaScript exceptions that goja raises as panics outside of a call (a throwing getter read with
// Object.Get, a throwing Proxy trap) are returned as errors.
func (set *scriptSet) guarded(vm *goja.Runtime, f func() error) (err error) {
	t := time.AfterFunc(set.timeout, func() { vm.Interrupt(fmt.Sprintf("timed out after %v (KESTREL_SCRIPT_TIMEOUT)", set.timeout)) })
	defer func() {
		t.Stop()
		vm.ClearInterrupt()
	}()
	defer func() {
		switch r := recover().(type) {
		case nil:
		case *goja.Exception:
			err = r
		case *goja.InterruptedError:
			err = r
		default:
			panic(r)
		}
	}()
	return f()
}

type scriptMeta struct {
	script int
	kinds  []Kind
}

// loadScriptRules loads the rule scripts paths (.js, or .ts stripped of type syntax) and the
// modules they import, and returns their rules. A script without a default export is a library,
// not a rule. Imports may name files under roots and the scripts' own directories.
func loadScriptRules(paths []string, ruleSet string, roots ...string) ([]CustomRule, error) {
	timeout, err := scriptTimeout()
	if err != nil {
		return nil, err
	}
	graph, err := buildScriptModuleGraph(paths, roots)
	if err != nil {
		return nil, err
	}
	if err := graph.compile(); err != nil {
		return nil, err
	}
	set := &scriptSet{modules: graph.modules, timeout: timeout}
	// Read the rules' metadata in a throwaway engine.
	vm := goja.New()
	modules := newScriptModuleInstances(vm, set.modules)
	var rules []CustomRule
	for _, entry := range graph.entries {
		path := set.modules[entry].path
		var exports *goja.Object
		err := set.guarded(vm, func() error {
			var err error
			exports, err = modules.get(entry)
			return err
		})
		if err != nil {
			return nil, topModuleError(path, err)
		}
		var rule CustomRule
		var isRule bool
		err = set.guarded(vm, func() error {
			var err error
			rule, isRule, err = scriptRuleOf(set, entry, path, ruleSet, exports)
			return err
		})
		if err != nil {
			return nil, withScriptPath(path, err)
		}
		if isRule {
			rules = append(rules, rule)
		}
	}
	return rules, nil
}

// scriptRuleOf reads the rule of a rule module's exports (inside the set's guard: the export's
// properties may run script code) and registers it in set. A module without a default export
// is a library (false).
func scriptRuleOf(set *scriptSet, entry int, path, ruleSet string, exports *goja.Object) (CustomRule, bool, error) {
	def := exports.Get("default")
	if def == nil || goja.IsUndefined(def) {
		return CustomRule{}, false, nil
	}
	export, err := ruleExport(path, exports)
	if err != nil {
		return CustomRule{}, false, err
	}
	str := func(k string) (string, bool, error) {
		v := export.Get(k)
		if v == nil || goja.IsUndefined(v) || goja.IsNull(v) {
			return "", false, nil
		}
		s, ok := v.Export().(string)
		if !ok {
			return "", false, fmt.Errorf("%s: `%s`: not a string", path, k)
		}
		return s, true, nil
	}
	id, ok, err := str("id")
	if err != nil {
		return CustomRule{}, false, err
	}
	if !ok {
		return CustomRule{}, false, fmt.Errorf("%s: the default export needs an `id`", path)
	}
	if !validRuleID(id) {
		return CustomRule{}, false, fmt.Errorf("%s: rule id `%s` must be alphanumeric and start with a letter", path, id)
	}
	for _, k := range export.Keys() {
		if !slices.Contains(scriptExportKeys, k) {
			return CustomRule{}, false, fmt.Errorf("%s: rule `%s`: unknown key `%s` in the default export (allowed: %s)", path, id, k, strings.Join(scriptExportKeys, ", "))
		}
	}
	if _, _, err := str("description"); err != nil {
		return CustomRule{}, false, err
	}
	requiresTypes := false
	if v := export.Get("requiresTypes"); v != nil && !goja.IsUndefined(v) && !goja.IsNull(v) {
		b, ok := v.Export().(bool)
		if !ok {
			return CustomRule{}, false, fmt.Errorf("%s: `requiresTypes`: not a boolean", path)
		}
		requiresTypes = b
	}
	twoPhase, err := scriptShape(path, export)
	if err != nil {
		return CustomRule{}, false, err
	}
	visitKey := handlersKey(twoPhase)
	visit := export.Get(visitKey).(*goja.Object)
	// The rule's index in set.rules once registered (at the end).
	meta := &scriptMeta{script: len(set.rules)}
	for _, key := range visit.Keys() {
		kind, ok := nodeKindFromName(key)
		if !ok {
			return CustomRule{}, false, fmt.Errorf("%s: unknown node kind `%s` in `%s`", path, key, visitKey)
		}
		if _, ok := goja.AssertFunction(visit.Get(key)); !ok {
			return CustomRule{}, false, fmt.Errorf("%s: `%s.%s` must be a function", path, visitKey, key)
		}
		meta.kinds = append(meta.kinds, kind)
	}
	if len(meta.kinds) == 0 {
		return CustomRule{}, false, fmt.Errorf("%s: `%s` subscribes to no node kind", path, visitKey)
	}
	defaults := &YAML{Kind: YMap}
	for _, key := range []string{"active", "severity"} {
		v := export.Get(key)
		if v == nil || goja.IsUndefined(v) || goja.IsNull(v) {
			continue
		}
		switch x := v.Export().(type) {
		case bool:
			yamlPut(defaults, key, &YAML{Kind: YBool, Bool: x})
		case string:
			yamlPut(defaults, key, &YAML{Kind: YString, Str: x})
		default:
			return CustomRule{}, false, fmt.Errorf("%s: `%s`: must be a boolean or a string", path, key)
		}
	}
	if v := export.Get("aliases"); v != nil && !goja.IsUndefined(v) && !goja.IsNull(v) {
		aliases, err := scriptAliases(v.Export())
		if err != nil {
			return CustomRule{}, false, fmt.Errorf("%s: rule `%s`: `aliases`: %w", path, id, err)
		}
		yamlPut(defaults, "aliases", aliases)
	}
	// A script may report fixes: corrected under --auto-correct unless detekt.yml sets the
	// rule's autoCorrect: false.
	yamlPut(defaults, "autoCorrect", &YAML{Kind: YBool, Bool: true})
	m := RuleMeta{ID: id, RuleSet: ruleSet, ActiveByDefault: true, RequiresTypes: requiresTypes, Autocorrect: true}
	create := func(set *scriptSet, meta *scriptMeta) func(cfg *Config) (Rule, error) {
		return func(cfg *Config) (Rule, error) {
			r := &scriptRule{requiresTypes: requiresTypes, set: set, script: meta, options: optionsJSON(cfg)}
			if twoPhase {
				return &twoPhaseScriptRule{r}, nil
			}
			return r, nil
		}
	}
	// Another instance (`extends:`) evaluates the script in an engine of its own, so module
	// state is never shared between instances.
	instance := func() func(cfg *Config) (Rule, error) {
		own := &scriptSet{modules: set.modules, rules: []int{entry}, twoPhase: []bool{twoPhase}, timeout: set.timeout}
		return create(own, &scriptMeta{script: 0, kinds: meta.kinds})
	}
	set.rules, set.twoPhase = append(set.rules, entry), append(set.twoPhase, twoPhase)
	return CustomRule{Meta: m, Defaults: &Config{layers: []*YAML{defaults}}, Create: create(set, meta), instance: instance}, true, nil
}

// scriptExportKeys are the keys a rule module's default export may have.
var scriptExportKeys = []string{"id", "description", "requiresTypes", "active", "severity", "aliases", "visit", "collect", "finish"}

// scriptAliases is the `aliases` of a default export (a name or a list of names: more
// @Suppress names of the rule, as detekt's `aliases`) as the rule setting.
func scriptAliases(v any) (*YAML, error) {
	var names []any
	switch x := v.(type) {
	case string:
		names = []any{x}
	case []any:
		names = x
	default:
		return nil, errors.New("must be a string or an array of strings")
	}
	seq := &YAML{Kind: YSeq, Seq: []*YAML{}}
	for _, n := range names {
		s, ok := n.(string)
		if !ok || strings.TrimSpace(s) == "" || strings.Contains(s, ",") {
			return nil, fmt.Errorf("%v: not a rule name (a non-empty string without commas)", n)
		}
		seq.Seq = append(seq.Seq, &YAML{Kind: YString, Str: s})
	}
	return seq, nil
}

// withScriptPath prefixes a JavaScript exception that escaped the guard with the script's path
// (the other errors name it already).
func withScriptPath(path string, err error) error {
	var ex *goja.Exception
	var interrupted *goja.InterruptedError
	if errors.As(err, &ex) || errors.As(err, &interrupted) {
		return fmt.Errorf("%s: %s", path, scriptError(err))
	}
	return err
}

// scriptShape checks the shape of a rule module's default export: a `visit` object (a
// single-file rule), or a `collect` object and a `finish` function (twoPhase).
func scriptShape(path string, export *goja.Object) (twoPhase bool, err error) {
	present := func(k string) bool {
		v := export.Get(k)
		return v != nil && !goja.IsUndefined(v) && !goja.IsNull(v)
	}
	switch {
	case present("visit") && present("collect"):
		return false, fmt.Errorf("%s: the default export has both `visit` and `collect` (a rule is single-file or two-phase)", path)
	case present("collect"):
		if _, ok := export.Get("collect").(*goja.Object); !ok {
			return false, fmt.Errorf("%s: `collect` must be an object", path)
		}
		if _, ok := goja.AssertFunction(export.Get("finish")); !ok {
			return false, fmt.Errorf("%s: a two-phase rule (`collect`) needs a `finish` function", path)
		}
		return true, nil
	case present("finish"):
		return false, fmt.Errorf("%s: `finish` needs a `collect` object (a two-phase rule)", path)
	}
	if _, ok := export.Get("visit").(*goja.Object); !ok {
		return false, fmt.Errorf("%s: the default export needs a `visit` object", path)
	}
	return false, nil
}

// handlersKey is the export key of a rule's node handlers.
func handlersKey(twoPhase bool) string {
	if twoPhase {
		return "collect"
	}
	return "visit"
}

// topModuleError is the error of evaluating the module at path (an interrupt names the module).
func topModuleError(path string, err error) error {
	var interrupted *goja.InterruptedError
	if errors.As(err, &interrupted) {
		return fmt.Errorf("%s: %s", path, scriptError(err))
	}
	return err
}

// ruleExport is the default export of a rule module.
func ruleExport(path string, exports *goja.Object) (*goja.Object, error) {
	o, ok := exports.Get("default").(*goja.Object)
	if !ok {
		return nil, fmt.Errorf("%s: the module must `export default` a rule object", path)
	}
	return o, nil
}

// scriptError is the message and stack of a script exception.
func scriptError(err error) string {
	var ex *goja.Exception
	if errors.As(err, &ex) {
		msg := ex.Value().String()
		if o, ok := ex.Value().(*goja.Object); ok {
			if m := o.Get("message"); m != nil && !goja.IsUndefined(m) {
				msg = m.String()
			}
		}
		return msg + "\n" + ex.String()
	}
	return err.Error()
}

// optionsJSON is the rule's configuration (detekt.yml entry over the defaults) as a JSON object
// for ctx.options.
func optionsJSON(cfg *Config) string {
	var b strings.Builder
	b.WriteByte('{')
	for i, k := range cfg.Keys() {
		if i > 0 {
			b.WriteByte(',')
		}
		jsonString(&b, k)
		b.WriteByte(':')
		yamlJSON(&b, cfg.Raw(k))
	}
	b.WriteByte('}')
	return b.String()
}

func yamlJSON(b *strings.Builder, y *YAML) {
	if y == nil {
		b.WriteString("null")
		return
	}
	switch y.Kind {
	case YString:
		jsonString(b, y.Str)
	case YInt:
		b.WriteString(strconv.FormatInt(y.Int, 10))
	case YReal:
		b.WriteString(y.Str)
	case YBool:
		b.WriteString(strconv.FormatBool(y.Bool))
	case YSeq:
		b.WriteByte('[')
		for i, x := range y.Seq {
			if i > 0 {
				b.WriteByte(',')
			}
			yamlJSON(b, x)
		}
		b.WriteByte(']')
	case YMap:
		b.WriteByte('{')
		for i, k := range y.Keys {
			if i > 0 {
				b.WriteByte(',')
			}
			jsonString(b, yamlKey(k))
			b.WriteByte(':')
			yamlJSON(b, y.Values[i])
		}
		b.WriteByte('}')
	default:
		b.WriteString("null")
	}
}

func jsonString(b *strings.Builder, s string) {
	b.WriteByte('"')
	for _, c := range s {
		switch {
		case c == '"':
			b.WriteString(`\"`)
		case c == '\\':
			b.WriteString(`\\`)
		case c == '\n':
			b.WriteString(`\n`)
		case c == '\r':
			b.WriteString(`\r`)
		case c == '\t':
			b.WriteString(`\t`)
		case c < 0x20:
			fmt.Fprintf(b, `\u%04x`, c)
		default:
			b.WriteRune(c)
		}
	}
	b.WriteByte('"')
}

// ----------------------------------------------------------------------------- execution

type scriptRule struct {
	requiresTypes bool
	set           *scriptSet
	script        *scriptMeta
	options       string
}

type scriptReport struct {
	node NodeID
	msg  string
	// fix: reported with a fix (edits validated, imports valid names).
	fix bool
	customFix
}

// fixOf reads the fix the prelude's ctx.report passes: edits as a flat [start, end, text, ...]
// array, the imports to add and those to remove if unused.
func (e *scriptEngine) fixOf(editsV, importsV, removeV goja.Value) (customFix, error) {
	flat, ok := editsV.Export().([]any)
	if !ok || len(flat)%3 != 0 {
		return customFix{}, errors.New("malformed fix")
	}
	offset := func(v any) (uint32, error) {
		var f float64
		switch x := v.(type) {
		case int64:
			f = float64(x)
		case float64:
			f = x
		default:
			return 0, fmt.Errorf("a fix offset must be a number, got %v", v)
		}
		if f != float64(int64(f)) || f < 0 || f > float64(len(e.tree.Text())) {
			return 0, fmt.Errorf("invalid fix offset %v: the file has %d bytes", v, len(e.tree.Text()))
		}
		return uint32(f), nil
	}
	var fix customFix
	for i := 0; i < len(flat); i += 3 {
		start, err := offset(flat[i])
		if err != nil {
			return customFix{}, err
		}
		end, err := offset(flat[i+1])
		if err != nil {
			return customFix{}, err
		}
		text, ok := flat[i+2].(string)
		if !ok {
			return customFix{}, errors.New("malformed fix")
		}
		fix.edits = append(fix.edits, Edit{Start: start, End: end, Replacement: text})
	}
	var err error
	if fix.edits, err = validateFixEdits(e.tree.Text(), fix.edits); err != nil {
		return customFix{}, err
	}
	names := func(v goja.Value, what string) ([]string, error) {
		list, ok := v.Export().([]any)
		if !ok {
			return nil, errors.New("malformed fix")
		}
		var out []string
		for _, x := range list {
			fq, ok := x.(string)
			if !ok || !validImportName(fq) {
				return nil, fmt.Errorf("ctx.fix.%s: `%v` is not a fully qualified name", what, x)
			}
			out = append(out, fq)
		}
		return out, nil
	}
	if fix.addImports, err = names(importsV, "addImport"); err != nil {
		return customFix{}, err
	}
	if fix.removeIfUnused, err = names(removeV, "removeImportIfUnused"); err != nil {
		return customFix{}, err
	}
	return fix, nil
}

// twoPhaseScriptRule is a script rule with `collect` and `finish` (projectRule).
type twoPhaseScriptRule struct{ *scriptRule }

// finishIndexProgram builds the index and the ctx a script's finish receives (the entries are
// IndexEntry JSON); reportAt takes an entry of the index, or an object with its file and range.
var finishIndexProgram = sync.OnceValues(func() (*goja.Program, error) {
	return goja.Compile("finish.js", `(function (entriesJSON, options, report) {
  "use strict";
  const entries = JSON.parse(entriesJSON);
  const at = new Map(), byKey = new Map();
  entries.forEach((e, i) => {
    at.set(e, i);
    let list = byKey.get(e.key);
    if (!list) byKey.set(e.key, (list = []));
    list.push(e);
  });
  const keys = [...byKey.keys()].sort();
  const index = {
    keys() { return keys.slice(); },
    get(key) { const l = byKey.get(String(key)); return l ? l.slice() : []; },
    entries() { return entries.slice(); },
  };
  const find = (entry) => {
    let i = at.get(entry);
    if (i === undefined && entry != null && Array.isArray(entry.range)) {
      i = entries.findIndex((e) => e.file === entry.file && e.range[0] === entry.range[0] && e.range[1] === entry.range[1]);
    }
    if (i === undefined || i < 0) throw new TypeError("ctx.reportAt: the anchor is not an entry of the index");
    return i;
  };
  const ctx = {
    options,
    semantic: null,
    reportAt(entry, message) { report(find(entry), String(message)); },
    // As ctx.option of the collect phase (node_helpers.js).
    option(name, def) {
      if (!Object.prototype.hasOwnProperty.call(options, name)) return def;
      const v = options[name];
      if (v === undefined || v === null) return def;
      if (Array.isArray(def) && typeof v === "string") return v.split(",").map((s) => s.trim()).filter((s) => s !== "");
      return v;
    },
  };
  return [index, ctx];
})`, true)
})

// finish runs the script's finish(index, ctx) in a fresh runtime with the script's modules
// (guarded by the set's timeout).
func (r *twoPhaseScriptRule) finish(entries string, report func(i int, message string) error) error {
	idx, err := finishIndexProgram()
	if err != nil {
		return fmt.Errorf("finish prelude: %s", scriptError(err))
	}
	vm := goja.New()
	entry := r.set.rules[r.script.script]
	path := r.set.modules[entry].path
	err = r.set.guarded(vm, func() error {
		exports, err := newScriptModuleInstances(vm, r.set.modules).get(entry)
		if err != nil {
			return topModuleError(path, err)
		}
		export, err := ruleExport(path, exports)
		if err != nil {
			return err
		}
		fin, ok := goja.AssertFunction(export.Get("finish"))
		if !ok {
			return fmt.Errorf("%s: `finish` must be a function", path)
		}
		mv, err := vm.RunProgram(idx)
		if err != nil {
			return err
		}
		mk, ok := goja.AssertFunction(mv)
		if !ok {
			return errors.New("finish prelude is not a function")
		}
		options, err := vm.RunString("(" + r.options + ")")
		if err != nil {
			return err
		}
		reportAt := func(c goja.FunctionCall) goja.Value {
			i := c.Argument(0).ToInteger()
			if i < 0 || i > math.MaxInt32 {
				panic(vm.NewTypeError("ctx.reportAt: invalid entry %d", i))
			}
			if err := report(int(i), c.Argument(1).String()); err != nil {
				panic(vm.NewTypeError("ctx.reportAt: %v", err))
			}
			return goja.Undefined()
		}
		pair, err := mk(goja.Undefined(), vm.ToValue(entries), options, vm.ToValue(reportAt))
		if err != nil {
			return err
		}
		args := pair.ToObject(vm)
		_, err = fin(export, args.Get("0"), args.Get("1"))
		return err
	})
	if err != nil {
		return fmt.Errorf("finish: %s", scriptError(err))
	}
	return nil
}

// scriptEngine is a goja runtime with all scripts of a set evaluated on one file's tree. Each
// file gets a fresh engine (FileContext.scriptEngines): what a script keeps in module state
// never depends on which files an engine saw before, so the results are deterministic.
type scriptEngine struct {
	vm *goja.Runtime
	// handlers per script: (kind, handler).
	handlers          [][]scriptHandler
	dispatch, makeCtx goja.Callable
	jsonParse         goja.Callable
	// What the natives see.
	ctx     *FileContext
	tree    *Tree
	sem     semantic.Semantic
	hasSem  bool
	reports []scriptReport
	emits   []emittedFact
}

type scriptHandler struct {
	kind Kind
	fn   goja.Value
}

var scriptKindNames = sync.OnceValues(func() ([]any, []byte) {
	names := make([]any, 0, LAST+1)
	trivia := make([]byte, 0, LAST+1)
	for k := Kind(0); k < LAST; k++ {
		names = append(names, k.String())
		trivia = append(trivia, boolByte(k.IsTrivia()))
	}
	return append(names, "__LAST"), append(trivia, 0)
})

func boolByte(b bool) byte {
	if b {
		return 1
	}
	return 0
}

// newScriptEngine evaluates the prelude and the scripts of set on the tree of ctx (guarded by
// the set's timeout: module code runs here).
func newScriptEngine(set *scriptSet, ctx *FileContext) (*scriptEngine, error) {
	e := &scriptEngine{vm: goja.New(), ctx: ctx, tree: ctx.Tree}
	e.sem, e.hasSem = ctx.Semantic()
	var err error
	if gerr := set.guarded(e.vm, func() error { err = e.init(set); return nil }); gerr != nil {
		return nil, gerr
	}
	return e, err
}

func (e *scriptEngine) init(set *scriptSet) error {
	vm := e.vm
	if err := vm.Set("__k", e.natives()); err != nil {
		return err
	}
	prelude, err := scriptPreludeProgram()
	if err != nil {
		return fmt.Errorf("prelude: %s", scriptError(err))
	}
	if _, err := vm.RunProgram(prelude); err != nil {
		return fmt.Errorf("prelude: %s", scriptError(err))
	}
	fn := func(name string) (goja.Callable, error) {
		f, ok := goja.AssertFunction(vm.Get(name))
		if !ok {
			return nil, fmt.Errorf("prelude: %s is not a function", name)
		}
		return f, nil
	}
	if e.dispatch, err = fn("__dispatch"); err != nil {
		return err
	}
	if e.makeCtx, err = fn("__makeCtx"); err != nil {
		return err
	}
	setTree, err := fn("__setTreeBuffers")
	if err != nil {
		return err
	}
	init, err := fn("__initKinds")
	if err != nil {
		return err
	}
	parse, ok := goja.AssertFunction(vm.Get("JSON").ToObject(vm).Get("parse"))
	if !ok {
		return errors.New("JSON.parse is not a function")
	}
	e.jsonParse = parse
	// node.kind is the kind's Rust name (as visit keys and is(kind) use it).
	names, trivia := scriptKindNames()
	tv, err := vm.RunString("(function (b) { return new Uint8Array(b); })")
	if err != nil {
		return err
	}
	toU8, _ := goja.AssertFunction(tv)
	trivia8, err := toU8(goja.Undefined(), vm.ToValue(vm.NewArrayBuffer(slices.Clone(trivia))))
	if err != nil {
		return fmt.Errorf("prelude: %s", scriptError(err))
	}
	if _, err := init(goja.Undefined(), vm.NewArray(names...), trivia8); err != nil {
		return fmt.Errorf("prelude: %s", scriptError(err))
	}
	if err := e.installTree(setTree, e.tree); err != nil {
		return fmt.Errorf("prelude: %s", scriptError(err))
	}
	modules := newScriptModuleInstances(vm, set.modules)
	for i, entry := range set.rules {
		path := set.modules[entry].path
		exports, err := modules.get(entry)
		if err != nil {
			return topModuleError(path, err)
		}
		export, err := ruleExport(path, exports)
		if err != nil {
			return err
		}
		visit, ok := export.Get(handlersKey(set.twoPhase[i])).(*goja.Object)
		if !ok {
			return fmt.Errorf("%s: the default export needs a `%s` object", path, handlersKey(set.twoPhase[i]))
		}
		var per []scriptHandler
		for _, key := range visit.Keys() {
			kind, ok := nodeKindFromName(key)
			if !ok {
				continue
			}
			per = append(per, scriptHandler{kind, visit.Get(key)})
		}
		e.handlers = append(e.handlers, per)
	}
	return nil
}

func (r *scriptRule) Check(ctx *FileContext) {
	type kindIDs struct {
		kind Kind
		ids  []any
	}
	var kinds []kindIDs
	for _, k := range r.script.kinds {
		nodes := ctx.Nodes(k)
		if len(nodes) == 0 {
			continue
		}
		ids := make([]any, len(nodes))
		for i, n := range nodes {
			ids[i] = int64(n)
		}
		kinds = append(kinds, kindIDs{k, ids})
	}
	if len(kinds) == 0 {
		return
	}
	e := ctx.scriptEngines[r.set]
	if e == nil {
		var err error
		if e, err = newScriptEngine(r.set, ctx); err != nil {
			ctx.Fail(fmt.Errorf("script rules: %w", err))
			return
		}
		if ctx.scriptEngines == nil {
			ctx.scriptEngines = map[*scriptSet]*scriptEngine{}
		}
		ctx.scriptEngines[r.set] = e
	}
	e.reports, e.emits = e.reports[:0], e.emits[:0]
	vm := e.vm
	err := r.set.guarded(vm, func() error {
		options, err := e.jsonParse(goja.Undefined(), vm.ToValue(r.options))
		if err != nil {
			return err
		}
		ruleCtx, err := e.makeCtx(goja.Undefined(), options, vm.ToValue(r.requiresTypes), vm.ToValue(r.set.twoPhase[r.script.script]))
		if err != nil {
			return err
		}
		for _, k := range kinds {
			for _, h := range e.handlers[r.script.script] {
				if h.kind == k.kind {
					if _, err := e.dispatch(goja.Undefined(), h.fn, vm.NewArray(k.ids...), ruleCtx); err != nil {
						return err
					}
				}
			}
		}
		return nil
	})
	if err != nil {
		ctx.Fail(fmt.Errorf("script rule %s: %s", ctx.current.ID, scriptError(err)))
		return
	}
	for _, rep := range e.reports {
		if rep.fix {
			ctx.reportCustomFix(rep.node, rep.msg, rep.customFix)
		} else {
			ctx.Report(rep.node, rep.msg)
		}
	}
	for _, em := range e.emits {
		ctx.emitFact(em.anchor, em.key, em.data)
	}
}

func bytesOf[T uint16 | int32 | uint32](s []T) []byte {
	if len(s) == 0 {
		return []byte{}
	}
	return unsafe.Slice((*byte)(unsafe.Pointer(&s[0])), len(s)*int(unsafe.Sizeof(s[0])))
}

// installTree passes the structure of a file's tree to the prelude's Node (__setTree), so that
// the properties scripts read on every visited node (kind, parent, children, range, text) are
// plain array reads in JS. Ranges are in bytes (as range reports them) and in UTF-16 units (to
// slice the file's JS string for text).
func (e *scriptEngine) installTree(setTree goja.Callable, t *Tree) error {
	n := t.Len()
	kinds, parents := make([]uint16, n), make([]int32, n)
	subtreeEnds, starts, starts16 := make([]uint32, n), make([]uint32, n), make([]uint32, n)
	text := t.Text()
	pos, pos16 := 0, uint32(0)
	for i := 0; i < n; i++ {
		id := NodeID(i)
		start := int(t.Start(id))
		pos16 += utf16Len(text[pos:start])
		pos = start
		kinds[i] = uint16(t.Kind(id))
		parents[i] = -1
		if p, ok := t.ParentOK(id); ok {
			parents[i] = int32(p)
		}
		subtreeEnds[i] = uint32(t.SubtreeEnd(id))
		starts[i] = uint32(start)
		starts16[i] = pos16
	}
	len16 := pos16 + utf16Len(text[pos:])
	vm := e.vm
	_, err := setTree(goja.Undefined(),
		vm.ToValue(vm.NewArrayBuffer(bytesOf(kinds))), vm.ToValue(vm.NewArrayBuffer(bytesOf(parents))),
		vm.ToValue(vm.NewArrayBuffer(bytesOf(subtreeEnds))), vm.ToValue(vm.NewArrayBuffer(bytesOf(starts))),
		vm.ToValue(vm.NewArrayBuffer(bytesOf(starts16))), vm.ToValue(len(text)), vm.ToValue(len16))
	return err
}

func utf16Len(b []byte) uint32 {
	n := uint32(0)
	for len(b) > 0 {
		r, size := utf8.DecodeRune(b)
		if r >= 0x10000 {
			n += 2
		} else {
			n++
		}
		b = b[size:]
	}
	return n
}

func optNode(n NodeID) int64 {
	if n == none {
		return -1
	}
	return int64(n)
}

func typeHandleNum(h semantic.TypeHandle, ok bool) int64 {
	if !ok {
		return -1
	}
	return int64(h)
}

func symHandleNum(h semantic.SymbolHandle, ok bool) int64 {
	if !ok {
		return -1
	}
	switch h.Kind {
	case semantic.HandleCallable:
		return int64(h.ID)
	case semantic.HandleClass:
		return 1<<32 + int64(h.ID)
	}
	return 2<<32 + int64(h.ID)
}

func symFrom(h int64) semantic.SymbolHandle {
	id := uint32(h & 0xffff_ffff)
	switch h >> 32 {
	case 0:
		return semantic.CallableHandle(id)
	case 1:
		return semantic.ClassHandle(id)
	}
	return semantic.TypeParameterHandle(id)
}

func (e *scriptEngine) natives() *goja.Object {
	vm := e.vm
	k := vm.NewObject()
	// Every native validates what scripts pass and never takes the process down: a Go panic of
	// a query on a forged handle becomes a JavaScript exception (which fails the rule run).
	set := func(name string, f func(goja.FunctionCall) goja.Value) {
		safe := func(c goja.FunctionCall) (v goja.Value) {
			defer func() {
				r := recover()
				if r == nil {
					return
				}
				switch r.(type) {
				case goja.Value, *goja.Exception, *goja.InterruptedError:
					panic(r)
				}
				panic(vm.NewGoError(fmt.Errorf("__k.%s: %v", name, r)))
			}()
			return f(c)
		}
		if err := k.Set(name, safe); err != nil {
			panic(err)
		}
	}
	node := func(c goja.FunctionCall, i int) NodeID {
		v := c.Argument(i).ToInteger()
		if v < 0 || v >= int64(e.tree.Len()) {
			panic(vm.NewTypeError("invalid node %d", v))
		}
		return NodeID(v)
	}
	num := func(n int64) goja.Value { return vm.ToValue(n) }
	str := func(s string) goja.Value { return vm.ToValue(s) }
	// Kinds, ranges, text, parents and children are read in JS from the file's arrays; only
	// the whole text crosses here, once per file.
	set("fileText", func(goja.FunctionCall) goja.Value { return str(string(e.tree.Text())) })
	set("name", func(c goja.FunctionCall) goja.Value {
		if n, ok := name(e.tree, node(c, 0)); ok {
			return str(n)
		}
		// rquickjs converts a Rust None to undefined.
		return goja.Undefined()
	})
	t := func() *Tree { return e.tree }
	set("callee", func(c goja.FunctionCall) goja.Value {
		n := node(c, 0)
		if t().Kind(n) != CALL_EXPRESSION {
			return num(-1)
		}
		return num(optNode(calleeExpression(t(), n)))
	})
	qualified := func(f func(*Tree, NodeID) NodeID) func(goja.FunctionCall) goja.Value {
		return func(c goja.FunctionCall) goja.Value {
			n := node(c, 0)
			if k := t().Kind(n); k != DOT_QUALIFIED_EXPRESSION && k != SAFE_ACCESS_EXPRESSION {
				return num(-1)
			}
			return num(optNode(f(t(), n)))
		}
	}
	set("receiver", qualified(receiverExpression))
	set("selector", qualified(selectorExpression))
	set("args", func(c goja.FunctionCall) goja.Value {
		n := node(c, 0)
		var out []any
		if t().Kind(n) == CALL_EXPRESSION {
			for _, a := range valueArguments(t(), n) {
				if x := argumentExpression(t(), a); x != none {
					out = append(out, int64(x))
				}
			}
		}
		return vm.NewArray(out...)
	})
	set("comments", func(c goja.FunctionCall) goja.Value {
		n := node(c, 0)
		maxBlank := c.Argument(1).ToInteger()
		if maxBlank < 0 {
			panic(vm.NewTypeError("maxBlankLines must not be negative"))
		}
		var b strings.Builder
		b.WriteString(`{"leading":`)
		commentsJSON(&b, t(), leadingComments(t(), n, int(maxBlank)))
		b.WriteString(`,"trailing":`)
		commentsJSON(&b, t(), trailingComments(t(), n))
		fmt.Fprintf(&b, `,"kdoc":%d}`, optNode(kdocOfNode(t(), n)))
		return str(b.String())
	})
	set("fileComments", func(goja.FunctionCall) goja.Value {
		var b strings.Builder
		commentsJSON(&b, t(), fileComments(t()))
		return str(b.String())
	})
	set("kdoc", func(c goja.FunctionCall) goja.Value {
		n := node(c, 0)
		if t().Kind(n) != DOC_COMMENT {
			panic(vm.NewTypeError("node %d is not a KDoc comment", n))
		}
		summary, tags := kdocSummaryAndTags(e.ctx, n)
		var b strings.Builder
		b.WriteString(`{"summary":`)
		jsonString(&b, summary)
		b.WriteString(`,"content":`)
		jsonString(&b, attachedCommentContent(t(), n))
		b.WriteString(`,"sections":[`)
		for i, tg := range tags {
			if i > 0 {
				b.WriteByte(',')
			}
			b.WriteString(`{"tag":`)
			jsonString(&b, tg.tag)
			b.WriteString(`,"subject":`)
			if tg.hasSubject {
				jsonString(&b, tg.subject)
			} else {
				b.WriteString("null")
			}
			b.WriteString(`,"text":`)
			jsonString(&b, tg.text)
			b.WriteByte('}')
		}
		b.WriteString("]}")
		return str(b.String())
	})
	set("fileInfo", func(goja.FunctionCall) goja.Value {
		f := fileInfoOf(e.ctx)
		var b strings.Builder
		b.WriteString(`{"path":`)
		jsonString(&b, f.path)
		b.WriteString(`,"name":`)
		jsonString(&b, f.name)
		b.WriteString(`,"extension":`)
		jsonString(&b, f.extension)
		b.WriteString(`,"packageName":`)
		jsonString(&b, packageName(t()))
		fmt.Fprintf(&b, `,"isScript":%v,"imports":[`, f.isScript())
		for i, imp := range fileImports(t(), e.ctx.kinds) {
			if i > 0 {
				b.WriteByte(',')
			}
			b.WriteString(`{"fqName":`)
			jsonString(&b, imp.fqName)
			b.WriteString(`,"alias":`)
			if imp.hasAlias {
				jsonString(&b, imp.alias)
			} else {
				b.WriteString("null")
			}
			fmt.Fprintf(&b, `,"star":%v}`, imp.star)
		}
		b.WriteString("]}")
		return str(b.String())
	})
	set("report", func(c goja.FunctionCall) goja.Value {
		r := scriptReport{node: node(c, 0), msg: c.Argument(1).String()}
		if len(c.Arguments) > 2 {
			r.fix = true
			var err error
			if r.customFix, err = e.fixOf(c.Argument(2), c.Argument(3), c.Argument(4)); err != nil {
				panic(vm.NewTypeError("ctx.report: %v", err))
			}
		}
		e.reports = append(e.reports, r)
		return goja.Undefined()
	})
	// emit(anchor, key, data JSON) records a fact of a two-phase rule.
	set("emit", func(c goja.FunctionCall) goja.Value {
		e.emits = append(e.emits, emittedFact{anchor: node(c, 0), key: c.Argument(1).String(), data: c.Argument(2).String()})
		return goja.Undefined()
	})
	edit := func(x Edit) goja.Value { return vm.NewArray(int64(x.Start), int64(x.End), x.Replacement) }
	set("addArgument", func(c goja.FunctionCall) goja.Value {
		x, err := addArgumentEdit(t(), node(c, 0), c.Argument(1).String())
		if err != nil {
			panic(vm.NewTypeError("ctx.fix.addArgument: %v", err))
		}
		return edit(x)
	})
	set("removeArgument", func(c goja.FunctionCall) goja.Value {
		key := c.Argument(1).Export()
		var x Edit
		var err error
		switch k := key.(type) {
		case string:
			x, err = removeArgumentEdit(t(), node(c, 0), k, -1)
		case int64:
			x, err = removeArgumentEdit(t(), node(c, 0), "", int(k))
		default:
			err = fmt.Errorf("expected a parameter name or an argument index, got %v", key)
		}
		if err != nil {
			panic(vm.NewTypeError("ctx.fix.removeArgument: %v", err))
		}
		return edit(x)
	})
	sem := func() (semantic.Semantic, bool) { return e.sem, e.hasSem }
	typeOf := func(f func(semantic.Semantic, NodeID) (semantic.Type, bool)) func(goja.FunctionCall) goja.Value {
		return func(c goja.FunctionCall) goja.Value {
			s, ok := sem()
			if !ok {
				return num(-1)
			}
			ty, ok := f(s, node(c, 0))
			return num(typeHandleNum(ty.H, ok))
		}
	}
	set("typeOf", typeOf(semantic.Semantic.ExpressionType))
	set("typeRef", typeOf(semantic.Semantic.TypeReference))
	symOf := func(f func(semantic.Semantic, NodeID) (semantic.Symbol, bool)) func(goja.FunctionCall) goja.Value {
		return func(c goja.FunctionCall) goja.Value {
			s, ok := sem()
			if !ok {
				return num(-1)
			}
			x, ok := f(s, node(c, 0))
			return num(symHandleNum(x.H, ok))
		}
	}
	set("reference", symOf(semantic.Semantic.Reference))
	set("declaration", symOf(semantic.Semantic.Declaration))
	ty := func(c goja.FunctionCall) semantic.TypeHandle { return semantic.TypeHandle(c.Argument(0).ToInteger()) }
	sym := func(c goja.FunctionCall) semantic.SymbolHandle { return symFrom(c.Argument(0).ToInteger()) }
	set("subtype", func(c goja.FunctionCall) goja.Value {
		s, ok := sem()
		return vm.ToValue(ok && s.Ty(ty(c)).IsSubtypeOf(c.Argument(1).String()))
	})
	jsonOr := func(def string, f func(s semantic.Semantic, c goja.FunctionCall) string) func(goja.FunctionCall) goja.Value {
		return func(c goja.FunctionCall) goja.Value {
			s, ok := sem()
			if !ok {
				return str(def)
			}
			return str(f(s, c))
		}
	}
	set("typeInfo", jsonOr("null", func(s semantic.Semantic, c goja.FunctionCall) string { return typeInfoJSON(s, ty(c)) }))
	set("symInfo", jsonOr("null", func(s semantic.Semantic, c goja.FunctionCall) string { return symInfoJSON(s, sym(c)) }))
	set("symAnnotations", jsonOr("[]", func(s semantic.Semantic, c goja.FunctionCall) string { return annotationsJSON(s, sym(c)) }))
	set("symParams", jsonOr("[]", func(s semantic.Semantic, c goja.FunctionCall) string { return paramsJSON(s, sym(c)) }))
	set("symReturn", func(c goja.FunctionCall) goja.Value {
		s, ok := sem()
		if !ok {
			return num(-1)
		}
		r, ok := s.Symbol(sym(c)).ReturnType()
		return num(typeHandleNum(r.H, ok))
	})
	symbols := func(f func(semantic.Symbol) []semantic.Symbol) func(goja.FunctionCall) goja.Value {
		return func(c goja.FunctionCall) goja.Value {
			var out []any
			if s, ok := sem(); ok {
				for _, o := range f(s.Symbol(sym(c))) {
					out = append(out, symHandleNum(o.H, true))
				}
			}
			return vm.NewArray(out...)
		}
	}
	set("symOverridden", symbols(semantic.Symbol.Overridden))
	set("symAllOverridden", symbols(semantic.Symbol.AllOverridden))
	set("typeClass", func(c goja.FunctionCall) goja.Value {
		s, ok := sem()
		if !ok {
			return num(-1)
		}
		x, ok := s.Ty(ty(c)).ClassSymbol()
		return num(symHandleNum(x.H, ok))
	})
	set("symMembers", symbols(func(x semantic.Symbol) []semantic.Symbol { return x.DeclaredMembers() }))
	set("symAllMembers", symbols(func(x semantic.Symbol) []semantic.Symbol {
		out := x.DeclaredMembers()
		for _, m := range x.MemberScopeCallables() {
			if !slices.ContainsFunc(out, func(d semantic.Symbol) bool { return d.H == m.H }) {
				out = append(out, m)
			}
		}
		return out
	}))
	set("symEnumEntries", symbols(semantic.Symbol.EnumEntries))
	set("symSealedInheritors", symbols(semantic.Symbol.SealedInheritors))
	set("whenInfo", func(c goja.FunctionCall) goja.Value {
		s, ok := sem()
		if !ok {
			return goja.Undefined()
		}
		w, ok := s.When(e.tree, node(c, 0))
		if !ok {
			return goja.Undefined()
		}
		return str(whenInfoJSON(w))
	})
	set("symSupertypes", func(c goja.FunctionCall) goja.Value {
		var out []any
		if s, ok := sem(); ok {
			for _, t := range s.Symbol(sym(c)).Supertypes() {
				out = append(out, typeHandleNum(t.H, true))
			}
		}
		return vm.NewArray(out...)
	})
	set("symSubtype", func(c goja.FunctionCall) goja.Value {
		s, ok := sem()
		return vm.ToValue(ok && s.Symbol(sym(c)).IsSubtypeOf(c.Argument(1).String()))
	})
	set("call", func(c goja.FunctionCall) goja.Value {
		s, ok := sem()
		if !ok {
			return goja.Undefined()
		}
		call, ok := s.Call(node(c, 0))
		if !ok {
			return goja.Undefined()
		}
		return str(callJSON(call))
	})
	e.baseNatives(set, node)
	set("diagnostics", jsonOr("[]", func(s semantic.Semantic, c goja.FunctionCall) string {
		var b strings.Builder
		b.WriteByte('[')
		for i, d := range s.DiagnosticsOn(node(c, 0)) {
			if i > 0 {
				b.WriteByte(',')
			}
			b.WriteString(`{"factory":`)
			jsonString(&b, d.Factory)
			b.WriteString(`,"message":`)
			jsonString(&b, d.Message)
			b.WriteByte('}')
		}
		b.WriteByte(']')
		return b.String()
	}))
	return k
}

// commentsJSON writes comments as [{id, kind, start, end, content}].
func commentsJSON(b *strings.Builder, t *Tree, cs []NodeID) {
	b.WriteByte('[')
	for i, c := range cs {
		if i > 0 {
			b.WriteByte(',')
		}
		fmt.Fprintf(b, `{"id":%d,"kind":"%s","start":%d,"end":%d,"content":`, c, commentKindName(t.Kind(c)), t.Start(c), t.End(c))
		jsonString(b, attachedCommentContent(t, c))
		b.WriteByte('}')
	}
	b.WriteByte(']')
}

func typeInfoJSON(s semantic.Semantic, h semantic.TypeHandle) string {
	t := s.Ty(h)
	var b strings.Builder
	b.WriteString(`{"fqName":`)
	if f, ok := t.FqName(); ok {
		jsonString(&b, f)
	} else {
		b.WriteString("null")
	}
	fmt.Fprintf(&b, `,"markedNullable":%v,"canBeNull":%v,"platform":%v,"rendered":`, t.IsMarkedNullable(), t.CanBeNull(), t.IsFlexible())
	jsonString(&b, t.Render())
	b.WriteString(`,"arguments":[`)
	for i, a := range t.Arguments() {
		if i > 0 {
			b.WriteByte(',')
		}
		h, ok := a.Ty()
		b.WriteString(strconv.FormatInt(typeHandleNum(h, ok), 10))
	}
	b.WriteString("]}")
	return b.String()
}

func symInfoJSON(s semantic.Semantic, h semantic.SymbolHandle) string {
	i := s.Symbol(h).Info()
	var b strings.Builder
	b.WriteString(`{"kind":`)
	jsonString(&b, i.Kind.String())
	for _, kv := range []struct {
		k  string
		v  string
		ok bool
	}{{"name", i.Name, true}, {"fqName", i.FqName, true}, {"id", i.ID, true}, {"containingClass", i.ContainingClass, i.HasContainingClass}} {
		fmt.Fprintf(&b, `,"%s":`, kv.k)
		if kv.ok {
			jsonString(&b, kv.v)
		} else {
			b.WriteString("null")
		}
	}
	b.WriteString(`,"classKind":`)
	if k, ok := classKindName(i.Kind); ok {
		jsonString(&b, k)
	} else {
		b.WriteString("null")
	}
	m := &i.Modifiers
	fmt.Fprintf(&b, `,"origin":"%s","visibility":"%s","modality":"%s","isExtension":%v,"isLocal":%v,"modifiers":{"override":%v,"suspend":%v,"inline":%v,"operator":%v,"infix":%v,"data":%v,"var":%v,"const":%v,"lateinit":%v,"inner":%v,"companion":%v,"external":%v,"expect":%v,"actual":%v,"value":%v,"funInterface":%v,"static":%v,"vararg":%v}}`,
		i.Origin, i.Visibility, i.Modality, i.IsExtension, i.IsLocal, m.IsOverride, m.IsSuspend, m.IsInline, m.IsOperator, m.IsInfix, m.IsData, m.IsVar, m.IsConst,
		m.IsLateinit, m.IsInner, m.IsCompanion, m.IsExternal, m.IsExpect, m.IsActual, m.IsValue, m.IsFunInterface, m.IsStatic, m.IsVararg)
	return b.String()
}

// classKindName is the script name of a class-like symbol kind (an enum entry counts as one).
func classKindName(k semantic.SymbolKind) (string, bool) {
	switch k {
	case semantic.KindClass:
		return "class", true
	case semantic.KindInterface:
		return "interface", true
	case semantic.KindEnumClass:
		return "enum", true
	case semantic.KindEnumEntry:
		return "enumEntry", true
	case semantic.KindObject, semantic.KindAnonymousObject:
		return "object", true
	case semantic.KindAnnotationClass:
		return "annotation", true
	}
	return "", false
}

func whenInfoJSON(w semantic.WhenInfo) string {
	var b strings.Builder
	fmt.Fprintf(&b, `{"subjectType":%d,"subjectKind":"%s","hasElse":%v,"exhaustive":%v`, typeHandleNum(w.Subject.H, w.HasSubject), w.Kind, w.HasElse, w.Exhaustive)
	for _, l := range []struct {
		k  string
		xs []string
	}{{"entries", w.Entries}, {"coveredEntries", w.Covered}, {"missingEntries", w.Missing}} {
		fmt.Fprintf(&b, `,"%s":[`, l.k)
		for i, x := range l.xs {
			if i > 0 {
				b.WriteByte(',')
			}
			jsonString(&b, x)
		}
		b.WriteByte(']')
	}
	b.WriteByte('}')
	return b.String()
}

func constantJSON(b *strings.Builder, v *semantic.ConstantValue) {
	switch v.Kind {
	case semantic.ConstBool:
		b.WriteString(strconv.FormatBool(v.Bool))
	case semantic.ConstChar:
		jsonString(b, string(v.Char))
	case semantic.ConstInt:
		b.WriteString(strconv.FormatInt(v.Int, 10))
	case semantic.ConstUInt:
		b.WriteString(strconv.FormatUint(v.UInt, 10))
	case semantic.ConstFloat:
		if f := v.Float; f-f == 0 {
			b.WriteString(strconv.FormatFloat(f, 'f', -1, 64))
		} else {
			b.WriteString("null")
		}
	case semantic.ConstString:
		jsonString(b, v.Str)
	case semantic.ConstEnum:
		jsonString(b, v.Str+"."+v.Entry)
	case semantic.ConstAnnotation:
		annotationJSON(b, v.Annotation)
	case semantic.ConstArray:
		b.WriteByte('[')
		for i := range v.Array {
			if i > 0 {
				b.WriteByte(',')
			}
			constantJSON(b, &v.Array[i])
		}
		b.WriteByte(']')
	default:
		b.WriteString("null")
	}
}

func annotationJSON(b *strings.Builder, a *semantic.AnnotationInfo) {
	b.WriteString(`{"fqName":`)
	jsonString(b, a.FqName)
	b.WriteString(`,"arguments":{`)
	for i := range a.Arguments {
		if i > 0 {
			b.WriteByte(',')
		}
		jsonString(b, a.Arguments[i].Name)
		b.WriteByte(':')
		constantJSON(b, &a.Arguments[i].Value)
	}
	b.WriteString("}}")
}

func annotationsJSON(s semantic.Semantic, h semantic.SymbolHandle) string {
	var b strings.Builder
	b.WriteByte('[')
	for i, a := range s.Symbol(h).Annotations() {
		if i > 0 {
			b.WriteByte(',')
		}
		annotationJSON(&b, &a)
	}
	b.WriteByte(']')
	return b.String()
}

func paramsJSON(s semantic.Semantic, h semantic.SymbolHandle) string {
	var b strings.Builder
	b.WriteByte('[')
	for i, p := range s.Symbol(h).ValueParameters() {
		if i > 0 {
			b.WriteByte(',')
		}
		b.WriteString(`{"name":`)
		jsonString(&b, p.Name)
		fmt.Fprintf(&b, `,"type":%d,"hasDefaultValue":%v,"vararg":%v}`, p.Ty, p.HasDefaultValue, p.HasVarargElement)
	}
	b.WriteByte(']')
	return b.String()
}

func callJSON(c semantic.Call) string {
	i := &c.Info
	var b strings.Builder
	b.WriteString(`{"kind":`)
	switch i.Kind {
	case semantic.CallFunction:
		jsonString(&b, "function")
	case semantic.CallVariableAccess:
		jsonString(&b, "variable")
	default:
		jsonString(&b, "reference")
	}
	b.WriteString(`,"fqName":`)
	jsonString(&b, c.FqName())
	owner := c.ImplicitReceiver()
	fmt.Fprintf(&b, `,"symbol":%d,"dispatch":%d,"extension":%d,"dispatchKind":"%s","extensionKind":"%s","implicitReceiver":%d,"returnType":%d,"implicitInvoke":%v,"arguments":[`,
		symHandleNum(i.Symbol, true), typeHandleNum(i.DispatchReceiver, i.HasDispatchReceiver), typeHandleNum(i.ExtensionReceiver, i.HasExtensionRecv),
		c.DispatchReceiverKind(), c.ExtensionReceiverKind(), symHandleNum(owner.Symbol, owner.Kind != 0), typeHandleNum(i.ReturnType, i.HasReturnType), i.IsImplicitInvoke)
	for n, a := range i.Arguments {
		if n > 0 {
			b.WriteByte(',')
		}
		fmt.Fprintf(&b, "[%d,%d]", a.Node, a.Parameter)
	}
	b.WriteString(`],"typeArguments":[`)
	for n, t := range i.TypeArguments {
		if n > 0 {
			b.WriteByte(',')
		}
		b.WriteString(strconv.FormatUint(uint64(t), 10))
	}
	b.WriteString("]}")
	return b.String()
}

// resolveScriptPaths are the script paths of a scripts: entry of a rules file: paths relative
// to the file, * globs in the file name part.
func resolveScriptPaths(base string, patterns []string) ([]string, error) {
	var out []string
	for _, p := range patterns {
		path := filepath.Join(base, p)
		name := filepath.Base(path)
		if !strings.Contains(name, "*") {
			if info, err := os.Stat(path); err != nil || !info.Mode().IsRegular() {
				return nil, fmt.Errorf("script `%s` not found", path)
			}
			out = append(out, path)
			continue
		}
		dir := filepath.Dir(path)
		re, err := regexp.Compile("^" + strings.ReplaceAll(regexp.QuoteMeta(name), `\*`, ".*") + "$")
		if err != nil {
			return nil, err
		}
		entries, err := os.ReadDir(dir)
		if err != nil {
			return nil, err
		}
		var found []string
		for _, en := range entries {
			f := filepath.Join(dir, en.Name())
			if info, err := os.Stat(f); err == nil && info.Mode().IsRegular() && re.MatchString(en.Name()) {
				found = append(found, f)
			}
		}
		slices.Sort(found)
		out = append(out, found...)
	}
	return out, nil
}
