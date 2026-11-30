package lint

// Script rules: JavaScript modules with an ESLint-like visitor API, run by an embedded
// JavaScript engine; the port of script/mod.rs. See docs/CUSTOM_RULES.md.
//
//	export default {
//	  id: "NoSleep",
//	  description: "Thread.sleep blocks the thread",
//	  requiresTypes: true,
//	  visit: {
//	    CALL_EXPRESSION(node, ctx) {
//	      if (ctx.semantic.call(node)?.fqName === "java.lang.Thread.sleep") ctx.report(node, "...");
//	    },
//	  },
//	};
//
// The Rust ktrs embeds QuickJS; the Go port embeds goja (pure Go), which has no ES modules, so a
// rule module is rewritten to a script that evaluates to its default export (moduleToScript).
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
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"unicode/utf8"
	"unsafe"

	"github.com/dop251/goja"

	"github.com/agatan/ktrs/go/internal/semantic"
	. "github.com/agatan/ktrs/go/internal/syntax"
)

// The script rule API on top of the native bridge __k (a copy of crates/ktrs_lint's
// script/prelude.js).
//
//go:embed script/prelude.js
var scriptPrelude string

// scriptPreludeGo installs a file's tree from array buffers (the Rust ktrs passes typed arrays
// directly).
const scriptPreludeGo = `
globalThis.__setTreeBuffers = function (kinds, parents, subtreeEnds, starts, starts16, len, len16) {
  __setTree(new Uint16Array(kinds), new Int32Array(parents), new Uint32Array(subtreeEnds), new Uint32Array(starts), new Uint32Array(starts16), len, len16);
};
`

// scriptSet are the loaded scripts of one rules file (or --rules argument), shared by all their
// rules.
type scriptSet struct {
	// paths and js (rewritten to scripts) of the rule modules.
	paths, js []string
	engines   sync.Pool
}

type scriptMeta struct {
	script int
	kinds  []Kind
}

// loadScriptRules loads paths (.js, or .ts stripped of type syntax) and returns their rules.
func loadScriptRules(paths []string, ruleSet string) ([]CustomRule, error) {
	set := &scriptSet{}
	for _, p := range paths {
		text, err := os.ReadFile(p)
		if err != nil {
			return nil, err
		}
		src := string(text)
		if ext := filepath.Ext(p); ext == ".ts" || ext == ".mts" {
			if src, err = stripTypeScript(src); err != nil {
				return nil, fmt.Errorf("%s: %w", p, err)
			}
		}
		js, err := moduleToScript(src)
		if err != nil {
			return nil, fmt.Errorf("%s: %w", p, err)
		}
		set.paths, set.js = append(set.paths, p), append(set.js, js)
	}
	set.engines.New = func() any { return nil }
	// Read the rules' metadata in a throwaway engine.
	vm := goja.New()
	var rules []CustomRule
	for i, path := range set.paths {
		export, err := evaluateScript(vm, path, set.js[i])
		if err != nil {
			return nil, err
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
			return nil, err
		}
		if !ok {
			return nil, fmt.Errorf("%s: the default export needs an `id`", path)
		}
		if !validRuleID(id) {
			return nil, fmt.Errorf("%s: rule id `%s` must be alphanumeric and start with a letter", path, id)
		}
		if _, _, err := str("description"); err != nil {
			return nil, err
		}
		requiresTypes := false
		if v := export.Get("requiresTypes"); v != nil && !goja.IsUndefined(v) && !goja.IsNull(v) {
			b, ok := v.Export().(bool)
			if !ok {
				return nil, fmt.Errorf("%s: `requiresTypes`: not a boolean", path)
			}
			requiresTypes = b
		}
		visit, ok := export.Get("visit").(*goja.Object)
		if !ok {
			return nil, fmt.Errorf("%s: the default export needs a `visit` object", path)
		}
		meta := &scriptMeta{script: i}
		for _, key := range visit.Keys() {
			kind, ok := nodeKindFromName(key)
			if !ok {
				return nil, fmt.Errorf("%s: unknown node kind `%s` in `visit`", path, key)
			}
			if _, ok := goja.AssertFunction(visit.Get(key)); !ok {
				return nil, fmt.Errorf("%s: `visit.%s` must be a function", path, key)
			}
			meta.kinds = append(meta.kinds, kind)
		}
		if len(meta.kinds) == 0 {
			return nil, fmt.Errorf("%s: `visit` subscribes to no node kind", path)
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
				return nil, fmt.Errorf("%s: `%s`: must be a boolean or a string", path, key)
			}
		}
		m := RuleMeta{ID: id, RuleSet: ruleSet, ActiveByDefault: true, RequiresTypes: requiresTypes}
		rules = append(rules, CustomRule{Meta: m, Defaults: &Config{layers: []*YAML{defaults}}, Create: func(cfg *Config) (Rule, error) {
			return &scriptRule{id: id, requiresTypes: requiresTypes, set: set, script: meta, options: optionsJSON(cfg)}, nil
		}})
	}
	return rules, nil
}

// evaluateScript evaluates a rewritten rule module: its default export.
func evaluateScript(vm *goja.Runtime, path, js string) (*goja.Object, error) {
	v, err := vm.RunScript(path, js)
	if err != nil {
		return nil, fmt.Errorf("%s: %s", path, scriptError(err))
	}
	o, ok := v.(*goja.Object)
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
	id            string
	requiresTypes bool
	set           *scriptSet
	script        *scriptMeta
	options       string
}

type scriptReport struct {
	node NodeID
	msg  string
}

// scriptEngine is a goja runtime with all scripts of a set evaluated, used by one goroutine at
// a time.
type scriptEngine struct {
	vm *goja.Runtime
	// handlers per script: (kind, handler).
	handlers                   [][]scriptHandler
	dispatch, makeCtx, setTree goja.Callable
	jsonParse                  goja.Callable
	// file is the serial of the file whose arrays are installed (0: none).
	file uint64
	// What the natives see while a handler runs.
	tree    *Tree
	sem     semantic.Semantic
	hasSem  bool
	reports []scriptReport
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

func newScriptEngine(set *scriptSet) (*scriptEngine, error) {
	e := &scriptEngine{vm: goja.New()}
	vm := e.vm
	if err := vm.Set("__k", e.natives()); err != nil {
		return nil, err
	}
	if _, err := vm.RunScript("prelude.js", scriptPrelude+scriptPreludeGo); err != nil {
		return nil, fmt.Errorf("prelude: %s", scriptError(err))
	}
	fn := func(name string) (goja.Callable, error) {
		f, ok := goja.AssertFunction(vm.Get(name))
		if !ok {
			return nil, fmt.Errorf("prelude: %s is not a function", name)
		}
		return f, nil
	}
	var err error
	if e.dispatch, err = fn("__dispatch"); err != nil {
		return nil, err
	}
	if e.makeCtx, err = fn("__makeCtx"); err != nil {
		return nil, err
	}
	if e.setTree, err = fn("__setTreeBuffers"); err != nil {
		return nil, err
	}
	init, err := fn("__initKinds")
	if err != nil {
		return nil, err
	}
	parse, ok := goja.AssertFunction(vm.Get("JSON").ToObject(vm).Get("parse"))
	if !ok {
		return nil, errors.New("JSON.parse is not a function")
	}
	e.jsonParse = parse
	// node.kind is the kind's Rust name (as visit keys and is(kind) use it).
	names, trivia := scriptKindNames()
	tv, err := vm.RunString("(function (b) { return new Uint8Array(b); })")
	if err != nil {
		return nil, err
	}
	toU8, _ := goja.AssertFunction(tv)
	trivia8, err := toU8(goja.Undefined(), vm.ToValue(vm.NewArrayBuffer(slices.Clone(trivia))))
	if err != nil {
		return nil, fmt.Errorf("prelude: %s", scriptError(err))
	}
	if _, err := init(goja.Undefined(), vm.NewArray(names...), trivia8); err != nil {
		return nil, fmt.Errorf("prelude: %s", scriptError(err))
	}
	for i, path := range set.paths {
		export, err := evaluateScript(vm, path, set.js[i])
		if err != nil {
			return nil, err
		}
		visit, ok := export.Get("visit").(*goja.Object)
		if !ok {
			return nil, fmt.Errorf("%s: the default export needs a `visit` object", path)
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
	return e, nil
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
	e, _ := r.set.engines.Get().(*scriptEngine)
	if e == nil {
		var err error
		if e, err = newScriptEngine(r.set); err != nil {
			panic(fmt.Sprintf("script rules: %v", err))
		}
	}
	e.tree = ctx.Tree
	e.sem, e.hasSem = ctx.Semantic()
	e.reports = e.reports[:0]
	err := func() error {
		vm := e.vm
		if e.file != ctx.serial {
			if err := e.installTree(ctx.Tree); err != nil {
				return err
			}
			e.file = ctx.serial
		}
		options, err := e.jsonParse(goja.Undefined(), vm.ToValue(r.options))
		if err != nil {
			return err
		}
		ruleCtx, err := e.makeCtx(goja.Undefined(), options, vm.ToValue(r.requiresTypes))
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
	}()
	if err != nil {
		panic(fmt.Sprintf("script rule %s: %s", r.id, scriptError(err)))
	}
	reports := e.reports
	e.reports, e.tree, e.sem, e.hasSem = nil, nil, semantic.Semantic{}, false
	r.set.engines.Put(e)
	for _, rep := range reports {
		ctx.Report(rep.node, rep.msg)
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
func (e *scriptEngine) installTree(t *Tree) error {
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
	_, err := e.setTree(goja.Undefined(),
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
	set := func(name string, f func(goja.FunctionCall) goja.Value) {
		if err := k.Set(name, f); err != nil {
			panic(err)
		}
	}
	node := func(c goja.FunctionCall, i int) NodeID { return NodeID(c.Argument(i).ToInteger()) }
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
	set("report", func(c goja.FunctionCall) goja.Value {
		e.reports = append(e.reports, scriptReport{node(c, 0), c.Argument(1).String()})
		return goja.Undefined()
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
	set("symOverridden", func(c goja.FunctionCall) goja.Value {
		var out []any
		if s, ok := sem(); ok {
			for _, o := range s.Symbol(sym(c)).Overridden() {
				out = append(out, symHandleNum(o.H, true))
			}
		}
		return vm.NewArray(out...)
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
	m := &i.Modifiers
	fmt.Fprintf(&b, `,"origin":"%s","visibility":"%s","modality":"%s","isExtension":%v,"isLocal":%v,"modifiers":{"override":%v,"suspend":%v,"inline":%v,"operator":%v,"infix":%v,"data":%v,"var":%v,"const":%v,"lateinit":%v,"inner":%v,"companion":%v,"external":%v,"expect":%v,"actual":%v,"value":%v,"funInterface":%v,"static":%v,"vararg":%v}}`,
		i.Origin, i.Visibility, i.Modality, i.IsExtension, i.IsLocal, m.IsOverride, m.IsSuspend, m.IsInline, m.IsOperator, m.IsInfix, m.IsData, m.IsVar, m.IsConst,
		m.IsLateinit, m.IsInner, m.IsCompanion, m.IsExternal, m.IsExpect, m.IsActual, m.IsValue, m.IsFunInterface, m.IsStatic, m.IsVararg)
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
	fmt.Fprintf(&b, `,"symbol":%d,"dispatch":%d,"extension":%d,"returnType":%d,"implicitInvoke":%v,"arguments":[`,
		symHandleNum(i.Symbol, true), typeHandleNum(i.DispatchReceiver, i.HasDispatchReceiver), typeHandleNum(i.ExtensionReceiver, i.HasExtensionRecv),
		typeHandleNum(i.ReturnType, i.HasReturnType), i.IsImplicitInvoke)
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
