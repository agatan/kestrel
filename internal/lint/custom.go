package lint

// Declarative custom rules (kestrel-rules.yml): Kotlin code patterns with metavariables, ast-grep
// style combinators and ruleguard style type predicates over the semantic model; the port of
// custom/mod.rs. See docs/CUSTOM_RULES.md for the syntax.
//
// Rules are compiled once into matcher trees. Each rule runs only over the nodes of its anchor
// kinds (from the kind index), so the per-file cost is proportional to the number of candidate
// nodes, not to the file size times the number of rules. Rules without type predicates also run
// without type resolution.

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/semantic"
	. "github.com/agatan/kestrel/internal/syntax"
)

// CustomRulesFileName is the file looked up next to the detekt configuration.
const CustomRulesFileName = "kestrel-rules.yml"

// DefaultCustomRuleSet is the rule set id of custom rules unless the file sets ruleSet.
const DefaultCustomRuleSet = "custom"

// CustomRule is a custom rule ready to be added to an engine (Engine.AddCustomRules).
type CustomRule struct {
	Meta RuleMeta
	// Defaults are the rule's own settings (active, severity, includes, excludes, aliases),
	// below the detekt configuration of the rule.
	Defaults *Config
	// Create instantiates the rule with its effective configuration (detekt.yml over Defaults).
	Create func(cfg *Config) (Rule, error)
	// instance is the Create of another instance of a script rule (`extends:`), with its own
	// script engine (nil for other rules).
	instance func() func(cfg *Config) (Rule, error)
}

func isScriptPath(p string) bool {
	switch filepath.Ext(p) {
	case ".js", ".mjs", ".ts", ".mts":
		return true
	}
	return false
}

// LoadCustomRules loads a rules file: pattern rules (kestrel-rules.yml) or a script rule
// (.js/.ts).
func LoadCustomRules(path string) ([]CustomRule, error) {
	if isScriptPath(path) {
		rules, err := loadScriptRules([]string{path}, DefaultCustomRuleSet)
		if err == nil && len(rules) == 0 {
			err = fmt.Errorf("%s: no `export default` rule (a library module is imported by rules, not loaded as one)", path)
		}
		return rules, err
	}
	text, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	rules, err := parseCustomRules(string(text), filepath.Dir(path), true)
	if err != nil {
		return nil, fmt.Errorf("%s: %w", path, err)
	}
	return rules, nil
}

// CustomRuleInputFiles are the files LoadCustomRules reads for path: the rules file, the scripts
// its scripts: entries name and the modules they import (the inputs of cached lint results).
func CustomRuleInputFiles(path string) ([]string, error) {
	out := []string{path}
	entries, roots := []string{path}, []string{filepath.Dir(path)}
	if !isScriptPath(path) {
		text, err := os.ReadFile(path)
		if err != nil {
			return nil, err
		}
		doc, err := ParseYAML(string(text))
		if err != nil {
			return nil, fmt.Errorf("%s: invalid YAML: %w", path, err)
		}
		var patterns, libs []string
		for key, list := range map[string]*[]string{"scripts": &patterns, "lib": &libs} {
			if y := doc.Get(key); y != nil {
				if *list, err = yamlStringList(y, key); err != nil {
					return nil, fmt.Errorf("%s: %w", path, err)
				}
			}
		}
		if len(patterns) == 0 {
			return out, nil
		}
		if entries, roots, err = scriptEntries(filepath.Dir(path), patterns, libs); err != nil {
			return nil, fmt.Errorf("%s: %w", path, err)
		}
	}
	graph, err := buildScriptModuleGraph(entries, roots)
	if err != nil {
		return nil, err
	}
	real, err := realPath(path)
	if err != nil {
		return nil, err
	}
	for _, f := range graph.files() {
		if f != real && !slices.Contains(out, f) {
			out = append(out, f)
		}
	}
	return out, nil
}

// scriptEntries are the rule scripts of a rules file's scripts: patterns without the files
// under its lib: directories, and the directories their imports may name (the rules file's
// directory and the lib directories).
func scriptEntries(base string, patterns, libs []string) (entries, roots []string, err error) {
	paths, err := resolveScriptPaths(base, patterns)
	if err != nil {
		return nil, nil, err
	}
	roots = []string{base}
	var libDirs []string
	for _, l := range libs {
		dir := filepath.Join(base, l)
		if info, err := os.Stat(dir); err != nil || !info.IsDir() {
			return nil, nil, fmt.Errorf("lib directory `%s` not found", dir)
		}
		real, err := realPath(dir)
		if err != nil {
			return nil, nil, err
		}
		roots, libDirs = append(roots, dir), append(libDirs, real)
	}
	for _, p := range paths {
		real, err := realPath(p)
		if err != nil {
			return nil, nil, err
		}
		if !slices.ContainsFunc(libDirs, func(d string) bool { return within(d, real) }) {
			entries = append(entries, p)
		}
	}
	return entries, roots, nil
}

// ParseCustomRules parses and compiles pattern rules from YAML text (scripts: entries are not
// allowed here, see LoadCustomRules).
func ParseCustomRules(text string) ([]CustomRule, error) { return parseCustomRules(text, "", false) }

func yamlKey(k *YAML) string {
	if k.Kind == YString {
		return k.Str
	}
	s, _ := scalarString(k)
	return s
}

func parseCustomRules(text, base string, hasBase bool) ([]CustomRule, error) {
	doc, err := ParseYAML(text)
	if err != nil {
		return nil, fmt.Errorf("invalid YAML: %w", err)
	}
	if doc.Kind == YNull {
		return nil, nil
	}
	if doc.Kind != YMap {
		return nil, errors.New("the rules file must be a mapping with `rules:`")
	}
	ruleSet := DefaultCustomRuleSet
	var rulesYAML []*YAML
	var scripts, libs []string
	for i, k := range doc.Keys {
		v := doc.Values[i]
		switch {
		case k.Kind == YString && k.Str == "ruleSet":
			if v.Kind != YString {
				return nil, errors.New("`ruleSet` must be a string")
			}
			ruleSet = v.Str
		case k.Kind == YString && k.Str == "rules":
			if v.Kind != YSeq {
				return nil, errors.New("`rules` must be a list")
			}
			rulesYAML = v.Seq
		case k.Kind == YString && k.Str == "scripts":
			if scripts, err = yamlStringList(v, "scripts"); err != nil {
				return nil, err
			}
		case k.Kind == YString && k.Str == "lib":
			if libs, err = yamlStringList(v, "lib"); err != nil {
				return nil, err
			}
		default:
			return nil, fmt.Errorf("unknown key `%s` (expected `ruleSet`, `rules`, `scripts`, `lib`)", yamlKey(k))
		}
	}
	var out []CustomRule
	ids := map[string]bool{}
	// bases are the rules `extends:` entries can name.
	bases := map[string]ruleBase{}
	var derived []*YAML
	for _, r := range rulesYAML {
		if r.Kind == YMap && r.Get("extends") != nil {
			derived = append(derived, r)
			continue
		}
		rule, err := compileCustomRule(r, ruleSet)
		if err != nil {
			return nil, err
		}
		if ids[rule.Meta.ID] {
			return nil, fmt.Errorf("duplicate rule id `%s`", rule.Meta.ID)
		}
		ids[rule.Meta.ID] = true
		bases[rule.Meta.ID] = ruleBase{yaml: r}
		out = append(out, rule)
	}
	if len(scripts) > 0 {
		if !hasBase {
			return nil, errors.New("`scripts` need a rules file to resolve their paths against")
		}
		entries, roots, err := scriptEntries(base, scripts, libs)
		if err != nil {
			return nil, err
		}
		rules, err := loadScriptRules(entries, ruleSet, roots...)
		if err != nil {
			return nil, err
		}
		for _, rule := range rules {
			if ids[rule.Meta.ID] {
				return nil, fmt.Errorf("duplicate rule id `%s`", rule.Meta.ID)
			}
			ids[rule.Meta.ID] = true
			bases[rule.Meta.ID] = ruleBase{script: &rule}
			out = append(out, rule)
		}
	}
	rules, err := deriveCustomRules(derived, bases, ids, ruleSet)
	if err != nil {
		return nil, err
	}
	return append(out, rules...), nil
}

// ruleBase is a rule an `extends:` entry can name: a pattern rule (its effective YAML entry) or
// a script rule.
type ruleBase struct {
	yaml   *YAML
	script *CustomRule
}

// ruleSettings are the per-instance settings of a rule entry, never inherited by `extends:`.
var ruleSettings = []string{"active", "severity", "includes", "excludes", "aliases"}

// deriveCustomRules compiles the `extends: <ruleId>` entries: another instance of a rule of the
// same file with its own id, settings and options. The instance inherits the base's behaviour
// (match, message, description and severity of a pattern rule; the script and severity of a
// script rule), but not its activation, path filters, aliases, options or detekt.yml
// configuration. Entries may extend other entries in any order; along a chain the same holds
// for every step (an instance never sees the options of the entry it extends).
func deriveCustomRules(entries []*YAML, bases map[string]ruleBase, ids map[string]bool, ruleSet string) ([]CustomRule, error) {
	pending := map[string]*YAML{}
	var order []string
	for _, e := range entries {
		idY := e.Get("id")
		if idY == nil || idY.Kind != YString {
			return nil, errors.New("a rule needs an `id`")
		}
		id := idY.Str
		if ids[id] || pending[id] != nil {
			return nil, fmt.Errorf("duplicate rule id `%s`", id)
		}
		pending[id] = e
		order = append(order, id)
	}
	var out []CustomRule
	resolving := map[string]bool{}
	var resolve func(id string) (ruleBase, error)
	resolve = func(id string) (ruleBase, error) {
		if b, ok := bases[id]; ok {
			return b, nil
		}
		e := pending[id]
		if e == nil {
			return ruleBase{}, fmt.Errorf("unknown rule `%s`", id)
		}
		if resolving[id] {
			return ruleBase{}, fmt.Errorf("rule `%s`: `extends` cycle", id)
		}
		resolving[id] = true
		fail := func(format string, args ...any) (ruleBase, error) {
			return ruleBase{}, fmt.Errorf("rule `%s`: %s", id, fmt.Sprintf(format, args...))
		}
		baseID, ok := e.Get("extends").Str, e.Get("extends").Kind == YString
		if !ok {
			return fail("`extends` must be a rule id")
		}
		base, err := resolve(baseID)
		if err != nil {
			return fail("extends: %s", err)
		}
		var options *YAML
		for i, k := range e.Keys {
			switch key := yamlKey(k); key {
			case "id", "extends", "message", "description", "active", "severity", "includes", "excludes", "aliases":
			case "options":
				if options = e.Values[i]; options.Kind != YMap {
					return fail("`options` must be a mapping")
				}
			default:
				return fail("unknown key `%s` (an `extends` entry takes id, message, description, active, severity, includes, excludes, aliases, options)", key)
			}
		}
		var b ruleBase
		var rule CustomRule
		if base.yaml != nil {
			merged := &YAML{Kind: YMap}
			yamlPut(merged, "id", &YAML{Kind: YString, Str: id})
			for _, key := range []string{"message", "description", "severity", "match", "fix"} {
				if v := base.yaml.Get(key); v != nil {
					yamlPut(merged, key, v)
				}
			}
			// The `options:` defaults of the base's `fix` templates, the entry's over them.
			if baseOptions, ok := base.yaml.Get("options"), options != nil; baseOptions != nil || ok {
				opts := &YAML{Kind: YMap}
				for _, o := range []*YAML{baseOptions, options} {
					if o == nil {
						continue
					}
					for i, k := range o.Keys {
						yamlPut(opts, yamlKey(k), o.Values[i])
					}
				}
				yamlPut(merged, "options", opts)
			}
			for i, k := range e.Keys {
				if key := yamlKey(k); key != "id" && key != "extends" && key != "options" {
					yamlPut(merged, key, e.Values[i])
				}
			}
			if rule, err = compileCustomRule(merged, ruleSet); err != nil {
				return ruleBase{}, err
			}
			b = ruleBase{yaml: merged}
		} else {
			if e.Get("message") != nil {
				return fail("`message` applies to pattern rules; `%s` is a script rule", baseID)
			}
			if !validRuleID(id) {
				return fail("rule id must be alphanumeric and start with a letter")
			}
			defaults := &YAML{Kind: YMap}
			if options != nil {
				for i, k := range options.Keys {
					yamlPut(defaults, yamlKey(k), options.Values[i])
				}
			}
			for _, key := range ruleSettings {
				if v := e.Get(key); v != nil {
					yamlPut(defaults, key, v)
				}
			}
			layers := []*YAML{defaults}
			// Inherited: the script's severity and its autoCorrect default (script fixes).
			for _, l := range base.script.Defaults.layers {
				inherited := &YAML{Kind: YMap}
				for _, key := range []string{"severity", "autoCorrect"} {
					if v := (&Config{layers: []*YAML{l}}).Raw(key); v != nil {
						yamlPut(inherited, key, v)
					}
				}
				if len(inherited.Keys) > 0 {
					layers = append(layers, inherited)
				}
			}
			rule = CustomRule{Meta: base.script.Meta, Defaults: &Config{layers: layers}, Create: base.script.instance(), instance: base.script.instance}
			rule.Meta.ID = id
			b = ruleBase{script: &rule}
		}
		bases[id] = b
		out = append(out, rule)
		return b, nil
	}
	for _, id := range order {
		if _, err := resolve(id); err != nil {
			return nil, err
		}
	}
	return out, nil
}

func isASCIIAlpha(c byte) bool { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') }

func validRuleID(id string) bool {
	if id == "" || !isASCIIAlpha(id[0]) {
		return false
	}
	for i := 0; i < len(id); i++ {
		if !isASCIIAlpha(id[i]) && !(id[i] >= '0' && id[i] <= '9') {
			return false
		}
	}
	return true
}

func compileCustomRule(y *YAML, ruleSet string) (CustomRule, error) {
	if y.Kind != YMap {
		return CustomRule{}, errors.New("each rule must be a mapping")
	}
	idY := y.Get("id")
	if idY == nil || idY.Kind != YString {
		return CustomRule{}, errors.New("a rule needs an `id`")
	}
	id := idY.Str
	if !validRuleID(id) {
		return CustomRule{}, fmt.Errorf("rule id `%s` must be alphanumeric and start with a letter", id)
	}
	fail := func(format string, args ...any) (CustomRule, error) {
		return CustomRule{}, fmt.Errorf("rule `%s`: %s", id, fmt.Sprintf(format, args...))
	}
	for _, k := range y.Keys {
		switch key := yamlKey(k); key {
		case "id", "message", "description", "severity", "active", "includes", "excludes", "aliases", "match", "fix", "options":
		default:
			return fail("unknown key `%s`", key)
		}
	}
	msgY := y.Get("message")
	if msgY == nil || msgY.Kind != YString {
		return fail("a rule needs a `message`")
	}
	m := y.Get("match")
	if m == nil {
		return fail("a rule needs `match`")
	}
	matcher, err := compileMatcher(m)
	if err != nil {
		return fail("%s", err)
	}
	anchors, strength := matcher.anchors()
	ok := strength != anchorNone
	if !ok && matcher.usesCall() {
		anchors, ok = []Kind{CALL_EXPRESSION}, true
	}
	if !ok {
		return fail("cannot tell which nodes to visit: add `kind`, `pattern` or `call` to `match`")
	}
	slices.Sort(anchors)
	anchors = slices.Compact(anchors)
	// The rule's own settings, as a detekt config fragment.
	defaults := &YAML{Kind: YMap}
	for _, key := range []string{"active", "severity", "includes", "excludes", "aliases"} {
		if v := y.Get(key); v != nil {
			yamlPut(defaults, key, v)
		}
	}
	meta := RuleMeta{ID: id, RuleSet: ruleSet, ActiveByDefault: true, RequiresTypes: matcher.requiresTypes(), UsesTypes: matcher.usesTypes()}
	rule := &patternRule{matcher: matcher, anchors: anchors, message: parseCustomMessage(msgY.Str), usesBase: matcher.usesBase()}
	// options: the rule's own option defaults (${options.name} in `fix`), below detekt.yml.
	if o := y.Get("options"); o != nil {
		if o.Kind != YMap {
			return fail("`options` must be a mapping")
		}
		for i, k := range o.Keys {
			key := yamlKey(k)
			if defaults.Get(key) != nil || slices.Contains([]string{"active", "severity", "includes", "excludes", "aliases", "autoCorrect"}, key) {
				return fail("`options.%s` is a rule setting, not an option", key)
			}
			yamlPut(defaults, key, o.Values[i])
		}
	}
	create := func(*Config) (Rule, error) { return rule, nil }
	if f := y.Get("fix"); f != nil {
		if rule.fix, err = compileFix(f, matcher.boundMetavars()); err != nil {
			return fail("%s", err)
		}
		// Corrected under --auto-correct unless detekt.yml sets the rule's autoCorrect: false.
		meta.Autocorrect = true
		yamlPut(defaults, "autoCorrect", &YAML{Kind: YBool, Bool: true})
		if rule.fix.usesOptions() {
			create = func(cfg *Config) (Rule, error) {
				f, err := rule.fix.withOptions(cfg)
				if err != nil {
					return nil, fmt.Errorf("rule `%s`: %w", id, err)
				}
				r := *rule
				r.fix = f
				return &r, nil
			}
		}
	}
	return CustomRule{Meta: meta, Defaults: &Config{layers: []*YAML{defaults}}, Create: create}, nil
}

// ----------------------------------------------------------------------------- matchers

type matcherKind uint8

const (
	mKind matcherKind = iota
	mPattern
	// mRegex: the node's text matches (unanchored search).
	mRegex
	// mName: the declaration's name matches (unanchored search).
	mName
	mModifier
	mCall
	// mType: expression type, or the declared class of a CLASS/OBJECT_DECLARATION.
	mType
	// mAnnotatedWith: the declared symbol or the resolved callee/reference has an annotation
	// (FQ name).
	mAnnotatedWith
	mAll
	mAny
	mNot
	// mInside: some strict ancestor matches.
	mInside
	// mHas: some strict descendant matches.
	mHas
	// mWhere: constraints on metavariables bound by the matchers before it.
	mWhere
	// mComment: an attached comment (leading/trailing) whose content matches.
	mComment
	// mKDoc: the node's KDoc (absent, present, matching).
	mKDoc
	// mFile: the linted file's path, name and package.
	mFile
	// mDeclType: returnType, parameterType, propertyType.
	mDeclType
	// mDefaultValue: the default value of a parameter matches subs[0].
	mDefaultValue
	// mHasDefault: a parameter has a default value (flag 1) or not (flag 0).
	mHasDefault
	// mStringValue: the content of a string literal without templates matches (unanchored).
	mStringValue
	// mArgument: some written value argument matches.
	mArgument
	// mDirectlyInside: the parent, looking through wrapper nodes, matches.
	mDirectlyInside
	// mChild: some child, looking through wrapper nodes, matches.
	mChild
	mInsideLoop
	// mSupertype: some written supertype of a class or object matches (whole text).
	mSupertype
	// mNew: the declaration is (want) / is not (!want) absent in the base revision.
	mNew
	// mChanged: the declaration is new or its normalized text differs from the base revision
	// (want), or it is unchanged (!want).
	mChanged
)

// customMatcher is a compiled node predicate.
type customMatcher struct {
	kind     matcherKind
	nodeKind Kind
	pattern  *pattern
	regex    *regexp.Regexp
	text     string
	call     *callMatcher
	ty       *typeMatcher
	subs     []*customMatcher
	// where: metavariable names of subs.
	names   []string
	comment *commentMatcher
	kdoc    *kdocMatcher
	file    *fileMatcher
	flag    int8
	decl    *declTypeMatcher
	arg     *argumentMatcher
	loop    *loopMatcher
	// want: the value of new: / changed:.
	want bool
}

type commentPosition uint8

const (
	commentAny commentPosition = iota
	commentLeading
	commentTrailing
)

type commentMatcher struct {
	regex         *regexp.Regexp // nil: any comment
	position      commentPosition
	maxBlankLines int
}

type kdocMatcher struct {
	present bool
	regex   *regexp.Regexp
	// hasTag: a tag of each name exists; tagSubjects: each subject ($X: the text bound to X) is
	// the subject of a tag (of a hasTag name, if given).
	hasTag, tagSubjects []string
}

type fileMatcher struct {
	path, notPath []*Glob
	name, pkg     *regexp.Regexp
}

type argumentKey struct {
	index uint32
	name  string
	named bool
}

type callMatcher struct {
	callee                   []*regexp.Regexp
	receiverType, returnType *typeMatcher
	argumentCount            int // -1: any
	missingArgument          []string
	argKeys                  []argumentKey
	argMatchers              []*customMatcher
	calleeAnnotatedWith      string
	hasCalleeAnnotatedWith   bool
	// receiver: "" (any), "explicit", "implicit" or "none" (callReceiverMode).
	receiver string
}

// callReceiverMode is how a call passes its receivers: "explicit" when the dispatch or the
// extension receiver is written at the call site, else "implicit" when one is an implicit
// `this`, else "none".
func callReceiverMode(c semantic.Call) string {
	d, e := c.DispatchReceiverKind(), c.ExtensionReceiverKind()
	switch {
	case d == semantic.ReceiverExplicit || e == semantic.ReceiverExplicit:
		return "explicit"
	case d.IsImplicit() || e.IsImplicit():
		return "implicit"
	}
	return "none"
}

type typeMatcher struct {
	is, subtypeOf, notSubtypeOf []string
	nullable, platform          int8 // -1 any, 0 false, 1 true
}

func yamlStringList(y *YAML, what string) ([]string, error) {
	switch y.Kind {
	case YString:
		return []string{y.Str}, nil
	case YSeq:
		out := make([]string, 0, len(y.Seq))
		for _, x := range y.Seq {
			if x.Kind != YString {
				return nil, fmt.Errorf("`%s` must be a string or a list of strings", what)
			}
			out = append(out, x.Str)
		}
		return out, nil
	}
	return nil, fmt.Errorf("`%s` must be a string or a list of strings", what)
}

// customGlob: java.time.*.now, `*` matches any characters.
func customGlob(s string) (*regexp.Regexp, error) {
	return regexp.Compile("^" + strings.ReplaceAll(regexp.QuoteMeta(s), `\*`, ".*") + "$")
}

func yamlBool(y *YAML, what string) (int8, error) {
	if y.Kind != YBool {
		return 0, fmt.Errorf("`%s` must be true or false", what)
	}
	if y.Bool {
		return 1, nil
	}
	return 0, nil
}

func compileType(y *YAML) (*typeMatcher, error) {
	m := &typeMatcher{nullable: -1, platform: -1}
	var err error
	switch y.Kind {
	case YString, YSeq:
		m.subtypeOf, err = yamlStringList(y, "type")
		return m, err
	case YMap:
		for i, k := range y.Keys {
			v := y.Values[i]
			switch key := yamlKey(k); key {
			case "is":
				m.is, err = yamlStringList(v, "is")
			case "subtypeOf":
				m.subtypeOf, err = yamlStringList(v, "subtypeOf")
			case "notSubtypeOf":
				m.notSubtypeOf, err = yamlStringList(v, "notSubtypeOf")
			case "nullable":
				m.nullable, err = yamlBool(v, "nullable")
			case "platform":
				m.platform, err = yamlBool(v, "platform")
			default:
				return nil, fmt.Errorf("unknown type predicate `%s` (expected is, subtypeOf, notSubtypeOf, nullable, platform)", key)
			}
			if err != nil {
				return nil, err
			}
		}
		return m, nil
	}
	return nil, errors.New("a type predicate must be a FQ class name, a list of them, or a mapping")
}

func compileCall(y *YAML) (*callMatcher, error) {
	if y.Kind != YMap {
		return nil, errors.New("`call` must be a mapping")
	}
	c := &callMatcher{argumentCount: -1}
	for i, k := range y.Keys {
		v := y.Values[i]
		var err error
		switch key := yamlKey(k); key {
		case "callee":
			var globs []string
			if globs, err = yamlStringList(v, "callee"); err != nil {
				return nil, err
			}
			for _, g := range globs {
				re, err := customGlob(g)
				if err != nil {
					return nil, err
				}
				c.callee = append(c.callee, re)
			}
		case "receiverType":
			c.receiverType, err = compileType(v)
		case "returnType":
			c.returnType, err = compileType(v)
		case "argumentCount":
			if v.Kind != YInt || v.Int < 0 {
				return nil, errors.New("`argumentCount` must be a non-negative integer")
			}
			c.argumentCount = int(v.Int)
		case "missingArgument":
			c.missingArgument, err = yamlStringList(v, "missingArgument")
		case "receiver":
			if v.Kind != YString || (v.Str != "explicit" && v.Str != "implicit" && v.Str != "none") {
				return nil, errors.New("`receiver` must be explicit, implicit or none")
			}
			c.receiver = v.Str
		case "annotatedWith":
			if v.Kind != YString {
				return nil, errors.New("`annotatedWith` must be a FQ annotation name")
			}
			c.calleeAnnotatedWith, c.hasCalleeAnnotatedWith = v.Str, true
		case "arguments":
			if v.Kind != YMap {
				return nil, errors.New("`arguments` must map parameter names or indices to matchers")
			}
			for j, ak := range v.Keys {
				var key argumentKey
				switch {
				case ak.Kind == YInt && ak.Int >= 0:
					key.index = uint32(ak.Int)
				case ak.Kind == YString:
					if n, err := strconv.ParseUint(ak.Str, 10, 32); err == nil {
						key.index = uint32(n)
					} else {
						key.name, key.named = ak.Str, true
					}
				default:
					return nil, errors.New("`arguments` keys must be parameter names or indices")
				}
				m, err := compileMatcher(v.Values[j])
				if err != nil {
					return nil, err
				}
				c.argKeys, c.argMatchers = append(c.argKeys, key), append(c.argMatchers, m)
			}
		default:
			return nil, fmt.Errorf("unknown call predicate `%s` (expected callee, receiver, receiverType, returnType, argumentCount, missingArgument, arguments, annotatedWith)", key)
		}
		if err != nil {
			return nil, err
		}
	}
	return c, nil
}

func compileMatcherList(y *YAML, what string) ([]*customMatcher, error) {
	if y.Kind != YSeq {
		return nil, fmt.Errorf("`%s` must be a list of matchers", what)
	}
	out := make([]*customMatcher, 0, len(y.Seq))
	for _, x := range y.Seq {
		m, err := compileMatcher(x)
		if err != nil {
			return nil, err
		}
		out = append(out, m)
	}
	return out, nil
}

// nodeKindFromName is the visitable kind named name: a node (non-token) kind by its Rust name
// (FUN) or its PSI debug name (FUNCTION), or a comment kind (EOL_COMMENT, BLOCK_COMMENT,
// KDOC/DOC_COMMENT).
func nodeKindFromName(name string) (Kind, bool) {
	switch name {
	case "EOL_COMMENT":
		return EOL_COMMENT, true
	case "BLOCK_COMMENT":
		return BLOCK_COMMENT, true
	case "KDOC", "KDoc", "DOC_COMMENT":
		return DOC_COMMENT, true
	}
	for k := LAST_TOKEN + 1; k < LAST; k++ {
		if k.String() == name || k.DebugName() == name {
			return k, true
		}
	}
	return 0, false
}

func yamlStr(v *YAML, msg string) (string, error) {
	if v.Kind != YString {
		return "", errors.New(msg)
	}
	return v.Str, nil
}

// compileMatcher compiles a matcher mapping; its keys are combined with AND (where last).
func compileMatcher(y *YAML) (*customMatcher, error) {
	if y.Kind != YMap {
		return nil, errors.New("a matcher must be a mapping")
	}
	var parts []*customMatcher
	var where *customMatcher
	for i, k := range y.Keys {
		v := y.Values[i]
		var m *customMatcher
		var err error
		var s string
		switch key := yamlKey(k); key {
		case "kind":
			if s, err = yamlStr(v, "`kind` must be a node kind name"); err != nil {
				return nil, err
			}
			nk, ok := nodeKindFromName(s)
			if !ok {
				return nil, fmt.Errorf("unknown node kind `%s`", s)
			}
			m = &customMatcher{kind: mKind, nodeKind: nk}
		case "pattern":
			if s, err = yamlStr(v, "`pattern` must be a string"); err != nil {
				return nil, err
			}
			p, err := parsePattern(s)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mPattern, pattern: p}
		case "regex", "name":
			if s, err = yamlStr(v, "`"+key+"` must be a string"); err != nil {
				return nil, err
			}
			re, err := compileCustomRegex(key, s)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mRegex, regex: re}
			if key == "name" {
				m.kind = mName
			}
		case "modifier":
			if s, err = yamlStr(v, "`modifier` must be a keyword"); err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mModifier, text: s}
		case "call":
			c, err := compileCall(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mCall, call: c}
		case "type":
			ty, err := compileType(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mType, ty: ty}
		case "subtypeOf", "notSubtypeOf":
			// Shorthands of type: { subtypeOf: ... } / type: { notSubtypeOf: ... }.
			names, err := yamlStringList(v, key)
			if err != nil {
				return nil, err
			}
			ty := &typeMatcher{nullable: -1, platform: -1}
			if key == "subtypeOf" {
				ty.subtypeOf = names
			} else {
				ty.notSubtypeOf = names
			}
			m = &customMatcher{kind: mType, ty: ty}
		case "annotatedWith":
			if s, err = yamlStr(v, "`annotatedWith` must be a FQ annotation name"); err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mAnnotatedWith, text: s}
		case "all", "any":
			subs, err := compileMatcherList(v, key)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mAll, subs: subs}
			if key == "any" {
				m.kind = mAny
			}
		case "not", "inside", "has":
			sub, err := compileMatcher(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: map[string]matcherKind{"not": mNot, "inside": mInside, "has": mHas}[key], subs: []*customMatcher{sub}}
		case "returnType", "parameterType", "propertyType":
			which := map[string]declTypeKind{"returnType": declReturnType, "parameterType": declParameterType, "propertyType": declPropertyType}[key]
			d, err := compileDeclType(key, which, v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mDeclType, decl: d}
		case "defaultValue", "directlyInside", "child":
			sub, err := compileMatcher(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: map[string]matcherKind{"defaultValue": mDefaultValue, "directlyInside": mDirectlyInside, "child": mChild}[key], subs: []*customMatcher{sub}}
		case "hasDefault":
			flag, err := yamlBool(v, key)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mHasDefault, flag: flag}
		case "stringValue":
			if v.Kind == YMap {
				if len(v.Keys) != 1 || yamlKey(v.Keys[0]) != "regex" {
					return nil, errors.New("`stringValue` must be a regex or `{ regex: ... }`")
				}
				v = v.Values[0]
			}
			if s, err = yamlStr(v, "`stringValue` must be a regex or `{ regex: ... }`"); err != nil {
				return nil, err
			}
			re, err := compileCustomRegex(key, s)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mStringValue, regex: re}
		case "argument":
			a, err := compileArgument(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mArgument, arg: a}
		case "insideLoop":
			l, err := compileInsideLoop(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mInsideLoop, loop: l}
		case "supertype":
			if s, err = yamlStr(v, "`supertype` must be a regex over the written supertype"); err != nil {
				return nil, err
			}
			re, err := compileFullRegex(key, s)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mSupertype, regex: re}
		case "new", "changed":
			want, err := yamlBool(v, key)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mNew, want: want == 1}
			if key == "changed" {
				m.kind = mChanged
			}
		case "where":
			if v.Kind != YMap {
				return nil, errors.New("`where` must map metavariables to matchers")
			}
			w := &customMatcher{kind: mWhere}
			for j, mk := range v.Keys {
				name := yamlKey(mk)
				stripped, ok := strings.CutPrefix(name, "$")
				if !ok {
					return nil, fmt.Errorf("`where` keys are metavariables like `$X`, got `%s`", name)
				}
				sub, err := compileMatcher(v.Values[j])
				if err != nil {
					return nil, err
				}
				w.names, w.subs = append(w.names, stripped), append(w.subs, sub)
			}
			where = w
			continue
		case "comment":
			c, err := compileComment(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mComment, comment: c}
		case "kdoc":
			d, err := compileKDoc(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mKDoc, kdoc: d}
		case "file":
			f, err := compileFile(v)
			if err != nil {
				return nil, err
			}
			m = &customMatcher{kind: mFile, file: f}
		default:
			return nil, fmt.Errorf("unknown matcher `%s` (expected kind, pattern, regex, name, modifier, call, type, subtypeOf, notSubtypeOf, annotatedWith, returnType, parameterType, propertyType, defaultValue, hasDefault, stringValue, argument, directlyInside, child, insideLoop, supertype, comment, kdoc, file, new, changed, all, any, not, inside, has, where)", key)
		}
		parts = append(parts, m)
	}
	if where != nil {
		parts = append(parts, where)
	}
	switch len(parts) {
	case 0:
		return nil, errors.New("empty matcher")
	case 1:
		return parts[0], nil
	}
	return &customMatcher{kind: mAll, subs: parts}, nil
}

func compileRegex(v *YAML, what string) (*regexp.Regexp, error) {
	s, err := yamlStr(v, "`"+what+"` must be a regular expression")
	if err != nil {
		return nil, err
	}
	return compileCustomRegex(what, s)
}

// compileComment: `comment: "<regex>"` or `comment: { regex, position, maxBlankLines }`.
func compileComment(y *YAML) (*commentMatcher, error) {
	c := &commentMatcher{}
	var err error
	if y.Kind == YString {
		c.regex, err = compileCustomRegex("comment", y.Str)
		return c, err
	}
	if y.Kind != YMap {
		return nil, errors.New("`comment` must be a regular expression or a mapping")
	}
	for i, k := range y.Keys {
		v := y.Values[i]
		switch key := yamlKey(k); key {
		case "regex":
			if c.regex, err = compileRegex(v, "regex"); err != nil {
				return nil, err
			}
		case "position":
			p, _ := scalarString(v)
			switch p {
			case "any":
				c.position = commentAny
			case "leading":
				c.position = commentLeading
			case "trailing":
				c.position = commentTrailing
			default:
				return nil, errors.New("`position` must be leading, trailing or any")
			}
		case "maxBlankLines":
			if v.Kind != YInt || v.Int < 0 {
				return nil, errors.New("`maxBlankLines` must be a non-negative integer")
			}
			c.maxBlankLines = int(v.Int)
		default:
			return nil, fmt.Errorf("unknown comment predicate `%s` (expected regex, position, maxBlankLines)", key)
		}
	}
	return c, nil
}

// compileKDoc: `kdoc: true|false` or `kdoc: { regex, hasTag, tagSubjects }` (implies a KDoc).
func compileKDoc(y *YAML) (*kdocMatcher, error) {
	switch y.Kind {
	case YBool:
		return &kdocMatcher{present: y.Bool}, nil
	case YMap:
	default:
		return nil, errors.New("`kdoc` must be true, false or a mapping")
	}
	d := &kdocMatcher{present: true}
	var err error
	for i, k := range y.Keys {
		v := y.Values[i]
		switch key := yamlKey(k); key {
		case "regex":
			d.regex, err = compileRegex(v, "regex")
		case "hasTag":
			d.hasTag, err = yamlStringList(v, "hasTag")
			for j, tag := range d.hasTag {
				d.hasTag[j] = strings.TrimPrefix(tag, "@")
			}
		case "tagSubjects":
			d.tagSubjects, err = yamlStringList(v, "tagSubjects")
		default:
			return nil, fmt.Errorf("unknown kdoc predicate `%s` (expected regex, hasTag, tagSubjects)", key)
		}
		if err != nil {
			return nil, err
		}
	}
	return d, nil
}

// compileFile: `file: { path, notPath, name, package }`.
func compileFile(y *YAML) (*fileMatcher, error) {
	if y.Kind != YMap {
		return nil, errors.New("`file` must be a mapping")
	}
	f := &fileMatcher{}
	globs := func(v *YAML, what string) ([]*Glob, error) {
		patterns, err := yamlStringList(v, what)
		if err != nil {
			return nil, err
		}
		var out []*Glob
		for _, p := range patterns {
			g, err := NewGlob(p)
			if err != nil {
				return nil, err
			}
			out = append(out, g)
		}
		return out, nil
	}
	var err error
	for i, k := range y.Keys {
		v := y.Values[i]
		switch key := yamlKey(k); key {
		case "path":
			f.path, err = globs(v, "path")
		case "notPath":
			f.notPath, err = globs(v, "notPath")
		case "name":
			f.name, err = compileRegex(v, "name")
		case "package":
			f.pkg, err = compileRegex(v, "package")
		default:
			return nil, fmt.Errorf("unknown file predicate `%s` (expected path, notPath, name, package)", key)
		}
		if err != nil {
			return nil, err
		}
	}
	return f, nil
}

// anchorStrength says how a matcher constrains the node kinds a rule visits.
type anchorStrength uint8

const (
	// anchorNone: the matcher can match any node kind.
	anchorNone anchorStrength = iota
	// anchorDefault: call-like predicates (call, argument) without a kind of their own: they
	// visit CALL_EXPRESSION unless another matcher of an `all` names the kinds (e.g. a pattern
	// rooted at DOT_QUALIFIED_EXPRESSION).
	anchorDefault
	// anchorExact: the matcher can only match these kinds.
	anchorExact
)

// anchors are the node kinds this matcher can match, with how firmly.
func (m *customMatcher) anchors() ([]Kind, anchorStrength) {
	switch m.kind {
	case mKind:
		return []Kind{m.nodeKind}, anchorExact
	case mPattern:
		if k, ok := m.pattern.rootKind(); ok {
			return []Kind{k}, anchorExact
		}
	case mCall, mArgument:
		return []Kind{CALL_EXPRESSION}, anchorDefault
	case mDeclType:
		return m.decl.anchors(), anchorExact
	case mDefaultValue, mHasDefault:
		return []Kind{VALUE_PARAMETER}, anchorExact
	case mStringValue:
		return []Kind{STRING_TEMPLATE}, anchorExact
	case mSupertype:
		return []Kind{CLASS, OBJECT_DECLARATION}, anchorExact
	case mAll:
		// The exact constraints intersect; default ones count only without exact ones.
		var acc [anchorExact + 1][]Kind
		var set [anchorExact + 1]bool
		for _, s := range m.subs {
			a, st := s.anchors()
			if st == anchorNone {
				continue
			}
			if !set[st] {
				acc[st], set[st] = a, true
				continue
			}
			acc[st] = slices.DeleteFunc(slices.Clone(acc[st]), func(k Kind) bool { return !slices.Contains(a, k) })
		}
		for _, st := range []anchorStrength{anchorExact, anchorDefault} {
			if set[st] {
				return acc[st], st
			}
		}
	case mAny:
		// The union of the alternatives' kinds: every alternative must name some.
		var acc []Kind
		strength := anchorExact
		for _, s := range m.subs {
			a, st := s.anchors()
			if st == anchorNone {
				return nil, anchorNone
			}
			acc, strength = append(acc, a...), min(strength, st)
		}
		return acc, strength
	}
	return nil, anchorNone
}

func (m *customMatcher) usesCall() bool {
	switch m.kind {
	case mCall, mArgument:
		return true
	case mAll, mAny:
		return slices.ContainsFunc(m.subs, (*customMatcher).usesCall)
	}
	return false
}

// usesBase: the matcher compares with the base revision (new:, changed:).
func (m *customMatcher) usesBase() bool {
	switch m.kind {
	case mNew, mChanged:
		return true
	case mArgument:
		return m.arg.value != nil && m.arg.value.usesBase()
	case mCall:
		return slices.ContainsFunc(m.call.argMatchers, (*customMatcher).usesBase)
	case mAll, mAny, mNot, mInside, mHas, mWhere, mDefaultValue, mDirectlyInside, mChild:
		return slices.ContainsFunc(m.subs, (*customMatcher).usesBase)
	}
	return false
}

func (m *customMatcher) requiresTypes() bool {
	switch m.kind {
	case mCall, mType, mAnnotatedWith:
		return true
	case mDeclType:
		return m.decl.ty != nil
	case mArgument:
		return m.arg.value != nil && m.arg.value.requiresTypes()
	case mAll, mAny, mNot, mInside, mHas, mWhere, mDefaultValue, mDirectlyInside, mChild:
		return slices.ContainsFunc(m.subs, (*customMatcher).requiresTypes)
	}
	return false
}

// usesTypes: the matcher runs without types and resolves more with them (insideLoop resolves
// the loop functions' callees).
func (m *customMatcher) usesTypes() bool {
	switch m.kind {
	case mInsideLoop:
		return true
	case mArgument:
		return m.arg.value != nil && m.arg.value.usesTypes()
	}
	return slices.ContainsFunc(m.subs, (*customMatcher).usesTypes)
}

// customCx is what matchers see of a file.
type customCx struct {
	// ctx is the linted file (its base revision for new: and changed:).
	ctx    *FileContext
	tree   *Tree
	sem    semantic.Semantic
	hasSem bool
	file   fileInfo
	// pkg is the package name (hasPkg: computed).
	pkg    string
	hasPkg bool
}

func (cx *customCx) packageName() string {
	if !cx.hasPkg {
		cx.pkg, cx.hasPkg = packageName(cx.tree), true
	}
	return cx.pkg
}

func (m *customMatcher) matches(cx *customCx, n NodeID, env *patternEnv) bool {
	t := cx.tree
	switch m.kind {
	case mKind:
		return t.Kind(n) == m.nodeKind
	case mPattern:
		return m.pattern.matches(t, n, env)
	case mRegex:
		return m.regex.MatchString(t.Str(n))
	case mName:
		name, ok := name(t, n)
		return ok && m.regex.MatchString(name)
	case mModifier:
		ml := modifierList(t, n)
		if ml == none {
			return false
		}
		for c := range children(t, ml) {
			if t.Kind(c).IsToken() && t.Str(c) == m.text {
				return true
			}
		}
		return false
	case mCall:
		return cx.hasSem && m.call.matches(cx, n, env)
	case mType:
		if !cx.hasSem {
			return false
		}
		if k := t.Kind(n); k == CLASS || k == OBJECT_DECLARATION {
			s, ok := cx.sem.Declaration(n)
			return ok && s.Kind().IsClassLike() && m.ty.matchesClass(s)
		}
		ty, ok := cx.sem.ExpressionType(n)
		return ok && m.ty.matches(ty)
	case mAnnotatedWith:
		if !cx.hasSem {
			return false
		}
		s, ok := cx.sem.Declaration(n)
		if !ok {
			var c semantic.Call
			if c, ok = cx.sem.Call(n); ok {
				s = c.Symbol()
			} else {
				s, ok = cx.sem.Reference(n)
			}
		}
		return ok && s.HasAnnotation(m.text)
	case mNew, mChanged:
		_, _, status, err := cx.ctx.baseDeclaration(n)
		if err != nil {
			cx.ctx.Fail(err)
			return false
		}
		switch status {
		case declNew:
			return m.want
		case declChanged:
			return m.want == (m.kind == mChanged)
		case declUnchanged:
			return !m.want
		}
		// No base revision, or not a keyed declaration: neither true nor false matches.
		return false
	case mAll:
		for _, s := range m.subs {
			if !s.matches(cx, n, env) {
				return false
			}
		}
		return true
	case mAny:
		for _, s := range m.subs {
			saved := env.clone()
			if s.matches(cx, n, env) {
				return true
			}
			*env = *saved
		}
		return false
	case mNot:
		return !m.subs[0].matches(cx, n, env.clone())
	case mInside:
		for a := range ancestors(t, n) {
			if m.subs[0].matches(cx, a, env.clone()) {
				return true
			}
		}
		return false
	case mHas:
		for d, e := n+1, t.SubtreeEnd(n); d < e; d++ {
			if !t.Kind(d).IsToken() && m.subs[0].matches(cx, d, env.clone()) {
				return true
			}
		}
		return false
	case mComment:
		return m.comment.matches(t, n)
	case mKDoc:
		return m.kdoc.matches(cx, n, env)
	case mFile:
		return m.file.matches(cx)
	case mDeclType:
		return m.decl.matches(cx, n)
	case mDefaultValue:
		if t.Kind(n) != VALUE_PARAMETER {
			return false
		}
		d := defaultValue(t, n)
		return d != none && m.subs[0].matches(cx, d, env)
	case mHasDefault:
		return t.Kind(n) == VALUE_PARAMETER && (defaultValue(t, n) != none) == (m.flag == 1)
	case mStringValue:
		if t.Kind(n) != STRING_TEMPLATE {
			return false
		}
		s, ok := stringValue(t, n)
		return ok && m.regex.MatchString(s)
	case mArgument:
		return m.arg.matches(cx, n, env)
	case mDirectlyInside:
		return directlyInside(cx, m.subs[0], n, env)
	case mChild:
		return hasChild(cx, m.subs[0], n, env)
	case mInsideLoop:
		return m.loop.matches(cx, n)
	case mSupertype:
		return supertypeMatches(t, m.regex, n)
	case mWhere:
		for i, name := range m.names {
			if x, ok := env.get(name); ok {
				if !m.subs[i].matches(cx, x, env.clone()) {
					return false
				}
				continue
			}
			xs, ok := env.getMulti(name)
			if !ok {
				return false
			}
			for _, x := range slices.Clone(xs) {
				if !m.subs[i].matches(cx, x, env.clone()) {
					return false
				}
			}
		}
		return true
	}
	return false
}

func (c *commentMatcher) matches(t *Tree, n NodeID) bool {
	var cs []NodeID
	if c.position != commentTrailing {
		cs = leadingComments(t, n, c.maxBlankLines)
	}
	if c.position != commentLeading {
		cs = append(cs, trailingComments(t, n)...)
	}
	if c.regex == nil {
		return len(cs) > 0
	}
	return slices.ContainsFunc(cs, func(x NodeID) bool { return c.regex.MatchString(attachedCommentContent(t, x)) })
}

func (d *kdocMatcher) matches(cx *customCx, n NodeID, env *patternEnv) bool {
	doc := kdocOfNode(cx.tree, n)
	if doc == none || !d.present {
		return (doc == none) != d.present
	}
	if d.regex != nil && !d.regex.MatchString(attachedCommentContent(cx.tree, doc)) {
		return false
	}
	if len(d.hasTag) == 0 && len(d.tagSubjects) == 0 {
		return true
	}
	_, tags := kdocSummaryAndTags(cx.ctx, doc)
	for _, name := range d.hasTag {
		if !slices.ContainsFunc(tags, func(tg kdocTag) bool { return tg.tag == name }) {
			return false
		}
	}
	for _, subject := range d.tagSubjects {
		if mv, ok := strings.CutPrefix(subject, "$"); ok {
			x, bound := env.get(mv)
			if !bound {
				return false
			}
			subject = cx.tree.Str(x)
		}
		if !slices.ContainsFunc(tags, func(tg kdocTag) bool {
			return tg.hasSubject && tg.subject == subject && (len(d.hasTag) == 0 || slices.Contains(d.hasTag, tg.tag))
		}) {
			return false
		}
	}
	return true
}

func (f *fileMatcher) matches(cx *customCx) bool {
	in := func(gs []*Glob) bool {
		return slices.ContainsFunc(gs, func(g *Glob) bool { return g.Matches(cx.file.relPath) || g.Matches(cx.file.path) })
	}
	if len(f.path) > 0 && !in(f.path) {
		return false
	}
	if in(f.notPath) {
		return false
	}
	if f.name != nil && !f.name.MatchString(cx.file.name) {
		return false
	}
	return f.pkg == nil || f.pkg.MatchString(cx.packageName())
}

func (m *typeMatcher) matches(ty semantic.Type) bool {
	if len(m.is) > 0 && !slices.ContainsFunc(m.is, ty.IsClass) {
		return false
	}
	if len(m.subtypeOf) > 0 && !slices.ContainsFunc(m.subtypeOf, ty.IsSubtypeOf) {
		return false
	}
	if slices.ContainsFunc(m.notSubtypeOf, ty.IsSubtypeOf) {
		return false
	}
	if m.nullable >= 0 && ty.CanBeNull() != (m.nullable == 1) {
		return false
	}
	return m.platform < 0 || ty.IsFlexible() == (m.platform == 1)
}

// matchesClass matches the type of a declared class: `is` is the class itself, `subtypeOf` and
// `notSubtypeOf` also see its direct and transitive superclasses and interfaces, and the type
// is neither nullable nor a platform type.
func (m *typeMatcher) matchesClass(class semantic.Symbol) bool {
	if len(m.is) > 0 && !slices.Contains(m.is, class.FqName()) {
		return false
	}
	if len(m.subtypeOf) > 0 && !slices.ContainsFunc(m.subtypeOf, class.IsSubtypeOf) {
		return false
	}
	if slices.ContainsFunc(m.notSubtypeOf, class.IsSubtypeOf) {
		return false
	}
	return m.nullable != 1 && m.platform != 1
}

// customCallExpression is the call expression with the syntactic arguments of a call-like node.
func customCallExpression(t *Tree, n NodeID) NodeID {
	switch t.Kind(n) {
	case CALL_EXPRESSION:
		return n
	case DOT_QUALIFIED_EXPRESSION, SAFE_ACCESS_EXPRESSION:
		if s := selectorExpression(t, n); s != none && t.Kind(s) == CALL_EXPRESSION {
			return s
		}
	}
	return none
}

func (c *callMatcher) matches(cx *customCx, n NodeID, env *patternEnv) bool {
	call, ok := cx.sem.Call(n)
	if !ok {
		return false
	}
	symbol := call.Symbol()
	if len(c.callee) > 0 && !c.calleeMatches(symbol) {
		return false
	}
	if c.receiver != "" && callReceiverMode(call) != c.receiver {
		return false
	}
	if c.receiverType != nil {
		r, ok := call.ExtensionReceiver()
		if !ok {
			r, ok = call.DispatchReceiver()
		}
		if !ok || !c.receiverType.matches(r) {
			return false
		}
	}
	if c.returnType != nil {
		r, ok := call.ReturnType()
		if !ok || !c.returnType.matches(r) {
			return false
		}
	}
	if c.argumentCount >= 0 {
		actual := 0
		if ce := customCallExpression(cx.tree, n); ce != none {
			actual = len(valueArguments(cx.tree, ce))
		}
		if actual != c.argumentCount {
			return false
		}
	}
	if c.hasCalleeAnnotatedWith && !symbol.HasAnnotation(c.calleeAnnotatedWith) {
		return false
	}
	if len(c.missingArgument) > 0 || len(c.argKeys) > 0 {
		params := symbol.ValueParameters()
		indexOf := func(name string) (uint32, bool) {
			for i, p := range params {
				if p.Name == name {
					return uint32(i), true
				}
			}
			return 0, false
		}
		for _, name := range c.missingArgument {
			// A parameter the callee does not have is not "missing".
			i, ok := indexOf(name)
			if !ok || len(call.ArgumentsOf(i)) > 0 {
				return false
			}
		}
		for k, key := range c.argKeys {
			index, ok := key.index, true
			if key.named {
				index, ok = indexOf(key.name)
			}
			if !ok {
				return false
			}
			nodes := call.ArgumentsOf(index)
			if len(nodes) == 0 {
				return false
			}
			for _, a := range nodes {
				if !c.argMatchers[k].matches(cx, a, env) {
					return false
				}
			}
		}
	}
	return true
}

// calleeMatches: the callee, or a declaration it overrides directly or transitively, has a
// matching FQ name, so `a.Base.run` also matches calls of `run` overrides in subclasses.
func (c *callMatcher) calleeMatches(symbol semantic.Symbol) bool {
	matches := func(s semantic.Symbol) bool {
		fq := s.Info().FqName
		return slices.ContainsFunc(c.callee, func(g *regexp.Regexp) bool { return g.MatchString(fq) })
	}
	return matches(symbol) || slices.ContainsFunc(symbol.AllOverridden(), matches)
}

// ----------------------------------------------------------------------------- rule

// customMessage is a message with $NAME metavariable references (odd indices: names).
type customMessage []string

func parseCustomMessage(s string) customMessage {
	var out customMessage
	text := ""
	rest := s
	for {
		i := strings.IndexByte(rest, '$')
		if i < 0 {
			break
		}
		n := metavarLen(rest[i+1:])
		if n == 0 {
			text += rest[:i+1]
			rest = rest[i+1:]
			continue
		}
		out = append(out, text+rest[:i], rest[i+1:i+1+n])
		text = ""
		rest = rest[i+1+n:]
	}
	return append(out, text+rest)
}

func (m customMessage) render(t *Tree, env *patternEnv) string {
	var s strings.Builder
	for i, seg := range m {
		if i%2 == 0 {
			s.WriteString(seg)
			continue
		}
		if n, ok := env.get(seg); ok {
			s.WriteString(t.Str(n))
		} else if ns, ok := env.getMulti(seg); ok {
			for j, n := range ns {
				if j > 0 {
					s.WriteString(", ")
				}
				s.WriteString(t.Str(n))
			}
		} else {
			s.WriteString("$" + seg)
		}
	}
	return s.String()
}

type patternRule struct {
	matcher *customMatcher
	anchors []Kind
	message customMessage
	// fix: the rule's `fix:` (nil: none).
	fix *patternFix
	// usesBase: the rule compares with the base revision; without one it reports nothing
	// (also through `not:`).
	usesBase bool
}

func (r *patternRule) Check(ctx *FileContext) {
	if r.usesBase && ctx.baseRev == nil {
		return
	}
	cx := &customCx{ctx: ctx, tree: ctx.Tree, file: fileInfoOf(ctx)}
	cx.sem, cx.hasSem = ctx.Semantic()
	env := &patternEnv{}
	type found struct {
		n     NodeID
		msg   string
		edits []Edit
	}
	var all []found
	for _, k := range r.anchors {
		for _, n := range ctx.Nodes(k) {
			env.clear()
			if r.matcher.matches(cx, n, env) {
				f := found{n: n, msg: r.message.render(cx.tree, env)}
				if r.fix != nil {
					f.edits = r.fix.edits(cx.tree, n, env)
				}
				all = append(all, f)
			}
		}
	}
	for _, f := range all {
		if r.fix != nil {
			ctx.reportCustomFix(f.n, f.msg, customFix{edits: f.edits, addImports: r.fix.imports, removeIfUnused: r.fix.removeImports})
		} else {
			ctx.Report(f.n, f.msg)
		}
	}
}
