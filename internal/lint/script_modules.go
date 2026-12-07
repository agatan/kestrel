package lint

// ES modules for script rules. goja has no module support, so every module (a rule, a library
// it imports, or the built-in `kestrel:std`) is rewritten to a factory function
//
//	(function (__kestrel_import) { "use strict"; const __kestrel_exports = ...; <imports> <exports> <body>; return __kestrel_exports; })
//
// whose imports call back into the loader with the imported module's index. The module graph is
// resolved and checked when the rules are loaded (missing modules, cycles, bare specifiers,
// paths outside the rules directories, unknown named imports are load errors); each module is
// compiled once per script set and the programs are shared by all engines. An engine evaluates a
// module the first time it is imported, so a library imported by several rules runs once per
// engine (once per file) and its top-level state is shared by those rules.

import (
	_ "embed"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/dop251/goja"
)

// scriptStdSpecifier names the built-in helper module.
const scriptStdSpecifier = "kestrel:std"

//go:embed script/std.js
var scriptStdSource string

// scriptModule is one module of a script set.
type scriptModule struct {
	// path is the module's absolute path (scriptStdSpecifier for the built-in module).
	path   string
	syntax *moduleSyntax
	// targets are the module indices of syntax.imports.
	targets []int
	program *goja.Program
}

// moduleSyntax is what the loader needs of a module's import and export declarations.
type moduleSyntax struct {
	// src is the module text (TypeScript already stripped).
	src     string
	imports []moduleImport
	// exports bind exported names to local bindings (`export const x`, `export { a as b }`).
	exports []moduleBinding
	// defaults are the offsets of `export default <expression>` (rewritten to an assignment).
	defaults []int
	// blanks are the byte ranges of module syntax erased from src.
	blanks [][2]int
}

// moduleImport is an import declaration or a re-export (`export ... from`).
type moduleImport struct {
	spec     string
	offset   int
	reexport bool
	// bindings: for an import, local names bound to imported names; for a re-export, exported
	// names bound to imported names. The imported name "*" is the module namespace.
	bindings []moduleBinding
	// star: `export * from "m"`.
	star bool
}

type moduleBinding struct{ name, imported string }

// jsStatementStarts end the lookahead over an `export const` declaration list (ASI).
var jsStatementStarts = []string{"export", "import", "function", "class", "const", "let", "var", "if", "for", "while", "do", "switch", "try", "return", "throw"}

// parseModuleSyntax finds the top-level import and export declarations of src.
func parseModuleSyntax(src string) (*moduleSyntax, error) {
	c, err := newJSCode(src)
	if err != nil {
		return nil, err
	}
	m := &moduleSyntax{src: src}
	t := c.t
	n := len(c.code)
	offset := func(k int) int {
		if k >= n {
			return len(src)
		}
		return c.toks[c.code[k]].start
	}
	malformed := func(what string, k int) error {
		return fmt.Errorf("malformed %s at offset %d", what, offset(k))
	}
	isIdent := func(k int) bool { return k < n && c.kind(k) == jsIdent }
	// specifier reads the module specifier string at k.
	specifier := func(k int) (string, error) {
		if k >= n || c.kind(k) != jsStr || strings.HasPrefix(t(k), "`") {
			return "", malformed("module specifier", k)
		}
		s, err := strconv.Unquote(`"` + strings.ReplaceAll(t(k)[1:len(t(k))-1], `"`, `\"`) + `"`)
		if err != nil {
			return "", malformed("module specifier", k)
		}
		return s, nil
	}
	// specifierList reads `{ a, b as c, }` at k; returns the bindings (name as written first,
	// alias second) and the index after `}`.
	specifierList := func(k int) ([][2]string, int, error) {
		var out [][2]string
		k++
		for k < n && t(k) != "}" {
			if !isIdent(k) {
				return nil, 0, malformed("specifier list", k)
			}
			name, alias := t(k), t(k)
			k++
			if t(k) == "as" {
				if !isIdent(k + 1) {
					return nil, 0, malformed("specifier list", k+1)
				}
				alias = t(k + 1)
				k += 2
			}
			out = append(out, [2]string{name, alias})
			if t(k) == "," {
				k++
			} else if t(k) != "}" {
				return nil, 0, malformed("specifier list", k)
			}
		}
		if k >= n {
			return nil, 0, malformed("specifier list", k)
		}
		return out, k + 1, nil
	}
	// statementEnd includes an optional `;` after the token before k.
	statementEnd := func(k int) int {
		if t(k) == ";" {
			return k + 1
		}
		return k
	}
	blank := func(a, b int) { m.blanks = append(m.blanks, c.span(a, b)) }
	export := func(name, local string) { m.exports = append(m.exports, moduleBinding{name, local}) }
	depth := 0
	for k := 0; k < n; k++ {
		s := t(k)
		switch s {
		case "{", "(", "[":
			depth++
			continue
		case "}", ")", "]":
			depth--
			continue
		}
		if depth != 0 || c.kind(k) != jsIdent {
			continue
		}
		// `import` and `export` are reserved words: at the module's top level they start a
		// declaration unless they are a property name (`a.export`).
		if p := t(k - 1); p == "." || p == "?." {
			continue
		}
		switch s {
		case "import":
			next := t(k + 1)
			if next == "(" || next == "." {
				continue
			}
			imp := moduleImport{}
			j := k + 1
			if c.kind(j) != jsStr {
				if isIdent(j) && (t(j+1) == "from" || t(j+1) == ",") {
					imp.bindings = append(imp.bindings, moduleBinding{t(j), "default"})
					j++
					if t(j) == "," {
						j++
					}
				}
				switch {
				case t(j) == "*":
					if t(j+1) != "as" || !isIdent(j+2) {
						return nil, malformed("import", j)
					}
					imp.bindings = append(imp.bindings, moduleBinding{t(j + 2), "*"})
					j += 3
				case t(j) == "{":
					list, after, err := specifierList(j)
					if err != nil {
						return nil, err
					}
					for _, b := range list {
						imp.bindings = append(imp.bindings, moduleBinding{b[1], b[0]})
					}
					j = after
				}
				if t(j) != "from" {
					return nil, malformed("import", j)
				}
				j++
			}
			spec, err := specifier(j)
			if err != nil {
				return nil, err
			}
			if t(j+1) == "with" || t(j+1) == "assert" {
				return nil, fmt.Errorf("import attributes are not supported (offset %d)", offset(j+1))
			}
			imp.spec, imp.offset = spec, offset(j)
			m.imports = append(m.imports, imp)
			end := statementEnd(j + 1)
			blank(k, end)
			k = end - 1
		case "export":
			switch next := t(k + 1); {
			case next == "default":
				d := k + 2
				if t(d) == "async" && t(d+1) == "function" {
					d++
				}
				nameAt := d + 1
				if t(d) == "function" && t(nameAt) == "*" {
					nameAt++
				}
				if (t(d) == "function" || t(d) == "class") && isIdent(nameAt) && t(nameAt) != "extends" {
					// A named declaration stays a declaration (functions stay hoisted).
					export("default", t(nameAt))
					blank(k, k+2)
				} else {
					m.defaults = append(m.defaults, offset(k))
					blank(k, k+2)
				}
				k++
			case next == "{":
				list, after, err := specifierList(k + 1)
				if err != nil {
					return nil, err
				}
				if t(after) == "from" {
					spec, err := specifier(after + 1)
					if err != nil {
						return nil, err
					}
					imp := moduleImport{spec: spec, offset: offset(after + 1), reexport: true}
					for _, b := range list {
						imp.bindings = append(imp.bindings, moduleBinding{b[1], b[0]})
					}
					m.imports = append(m.imports, imp)
					after = statementEnd(after + 2)
				} else {
					for _, b := range list {
						export(b[1], b[0])
					}
					after = statementEnd(after)
				}
				blank(k, after)
				k = after - 1
			case next == "*":
				j := k + 2
				imp := moduleImport{reexport: true}
				if t(j) == "as" {
					if !isIdent(j + 1) {
						return nil, malformed("export", j+1)
					}
					imp.bindings = []moduleBinding{{t(j + 1), "*"}}
					j += 2
				} else {
					imp.star = true
				}
				if t(j) != "from" {
					return nil, malformed("export", j)
				}
				spec, err := specifier(j + 1)
				if err != nil {
					return nil, err
				}
				imp.spec, imp.offset = spec, offset(j+1)
				m.imports = append(m.imports, imp)
				end := statementEnd(j + 2)
				blank(k, end)
				k = end - 1
			case next == "const" || next == "let" || next == "var":
				blank(k, k+1)
				// Declared names: the first one and the one after every top-level comma.
				j, d := k+2, 0
				for {
					if t(j) == "{" || t(j) == "[" {
						return nil, fmt.Errorf("destructuring in `export %s` is not supported; declare the names and `export { ... }` them (offset %d)", next, offset(j))
					}
					if !isIdent(j) {
						return nil, malformed("export", j)
					}
					export(t(j), t(j))
					for j++; j < n; j++ {
						x := t(j)
						if d == 0 && (x == "," || x == ";" || c.kind(j) == jsIdent && slices.Contains(jsStatementStarts, x)) {
							break
						}
						switch x {
						case "{", "(", "[":
							d++
						case "}", ")", "]":
							d--
						}
					}
					if t(j) != "," {
						break
					}
					j++
				}
			case next == "function" || next == "class" || next == "async" && t(k+2) == "function":
				j := k + 1
				if next == "async" {
					j++
				}
				j++
				if t(j) == "*" {
					j++
				}
				if !isIdent(j) {
					return nil, malformed("export", j)
				}
				export(t(j), t(j))
				blank(k, k+1)
			default:
				return nil, fmt.Errorf("unsupported `export %s` (offset %d)", next, offset(k))
			}
		}
	}
	seen := map[string]bool{}
	names := func(name string) error {
		if seen[name] {
			return fmt.Errorf("duplicate export `%s`", name)
		}
		seen[name] = true
		return nil
	}
	for _, e := range m.exports {
		if err := names(e.name); err != nil {
			return nil, err
		}
	}
	if len(m.defaults) > 0 {
		if err := names("default"); err != nil || len(m.defaults) > 1 {
			return nil, errors.New("duplicate export `default`")
		}
	}
	for _, imp := range m.imports {
		if imp.reexport {
			for _, b := range imp.bindings {
				if err := names(b.name); err != nil {
					return nil, err
				}
			}
		}
	}
	return m, nil
}

// script is the module rewritten to a factory function; targets are the module indices of
// m.imports. Everything inserted before the body stays on the first line, so line numbers in
// errors and stacks are the module's.
func (m *moduleSyntax) script(targets []int) string {
	out := []byte(m.src)
	for _, b := range m.blanks {
		for i := b[0]; i < b[1]; i++ {
			if out[i] != '\n' {
				out[i] = ' '
			}
		}
	}
	var b strings.Builder
	b.WriteString(`(function(__kestrel_import){"use strict";const __kestrel_exports=Object.create(null);const __kestrel_def=(k,g)=>Object.defineProperty(__kestrel_exports,k,{enumerable:true,get:g});`)
	mod := func(i int) string { return "__kestrel_m" + strconv.Itoa(i) }
	member := func(i int, imported string) string {
		if imported == "*" {
			return mod(i)
		}
		return mod(i) + "[" + strconv.Quote(imported) + "]"
	}
	for i, imp := range m.imports {
		fmt.Fprintf(&b, "const %s=__kestrel_import(%d);", mod(i), targets[i])
		if imp.reexport {
			continue
		}
		for _, bd := range imp.bindings {
			fmt.Fprintf(&b, "const %s=%s;", bd.name, member(i, bd.imported))
		}
	}
	for _, e := range m.exports {
		fmt.Fprintf(&b, "__kestrel_def(%s,()=>%s);", strconv.Quote(e.name), e.imported)
	}
	for i, imp := range m.imports {
		for _, bd := range imp.bindings {
			if imp.reexport {
				fmt.Fprintf(&b, "__kestrel_def(%s,()=>%s);", strconv.Quote(bd.name), member(i, bd.imported))
			}
		}
	}
	for i, imp := range m.imports {
		if imp.star {
			fmt.Fprintf(&b, `for(const k of Object.keys(%[1]s))if(k!=="default"&&!(k in __kestrel_exports))__kestrel_def(k,()=>%[1]s[k]);`, mod(i))
		}
	}
	last := 0
	for _, at := range m.defaults {
		b.Write(out[last:at])
		b.WriteString("__kestrel_exports.default=")
		last = at
	}
	b.Write(out[last:])
	b.WriteString("\n;return __kestrel_exports;})")
	return b.String()
}

// scriptModuleGraph resolves the modules reachable from the entry scripts.
type scriptModuleGraph struct {
	modules []*scriptModule
	// entries are the module indices of the entry scripts.
	entries []int
	// roots are the directories modules may be imported from (resolved through symlinks).
	roots []string
}

// buildScriptModuleGraph reads and parses entries and every module they import, transitively.
// Imports may only name `kestrel:std` or relative paths of files inside roots or the entries'
// directories. Modules are identified (and read) by their symlink-resolved paths.
func buildScriptModuleGraph(entries, roots []string) (*scriptModuleGraph, error) {
	g := &scriptModuleGraph{}
	roots = slices.Clone(roots)
	for _, e := range entries {
		roots = append(roots, filepath.Dir(e))
	}
	for _, r := range roots {
		real, err := realPath(r)
		if err != nil {
			return nil, err
		}
		g.roots = append(g.roots, real)
	}
	index := map[string]int{}
	const (
		visiting = 1
		done     = 2
	)
	var state []int
	var stack []string
	var visit func(path string) (int, error)
	visit = func(path string) (int, error) {
		if i, ok := index[path]; ok {
			return i, nil
		}
		src := scriptStdSource
		if path != scriptStdSpecifier {
			text, err := os.ReadFile(path)
			if err != nil {
				return 0, err
			}
			src = string(text)
			if ext := filepath.Ext(path); ext == ".ts" || ext == ".mts" {
				if src, err = stripTypeScript(src); err != nil {
					return 0, fmt.Errorf("%s: %w", path, err)
				}
			}
		}
		syn, err := parseModuleSyntax(src)
		if err != nil {
			return 0, fmt.Errorf("%s: %w", path, err)
		}
		i := len(g.modules)
		index[path] = i
		mod := &scriptModule{path: path, syntax: syn}
		g.modules = append(g.modules, mod)
		state = append(state, visiting)
		stack = append(stack, path)
		for _, imp := range syn.imports {
			target, err := g.resolve(path, imp.spec)
			if err != nil {
				return 0, fmt.Errorf("%s: import `%s`: %w", path, imp.spec, err)
			}
			if j, ok := index[target]; ok && state[j] == visiting {
				cycle := append(slices.Clone(stack[slices.Index(stack, target):]), target)
				return 0, fmt.Errorf("%s: import `%s`: import cycle %s", path, imp.spec, strings.Join(cycle, " -> "))
			}
			j, err := visit(target)
			if err != nil {
				return 0, err
			}
			mod.targets = append(mod.targets, j)
		}
		state[i] = done
		stack = stack[:len(stack)-1]
		return i, nil
	}
	for _, e := range entries {
		real, err := realPath(e)
		if err != nil {
			return nil, err
		}
		i, err := visit(real)
		if err != nil {
			return nil, err
		}
		g.entries = append(g.entries, i)
	}
	if err := g.checkNamedImports(); err != nil {
		return nil, err
	}
	return g, nil
}

func realPath(p string) (string, error) {
	abs, err := filepath.Abs(p)
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(abs)
}

func within(root, p string) bool {
	rel, err := filepath.Rel(root, p)
	return err == nil && rel != ".." && !strings.HasPrefix(rel, ".."+string(filepath.Separator)) && !filepath.IsAbs(rel)
}

// resolve resolves the specifier spec of an import in the module at from.
func (g *scriptModuleGraph) resolve(from, spec string) (string, error) {
	if spec == scriptStdSpecifier {
		return spec, nil
	}
	if !strings.HasPrefix(spec, "./") && !strings.HasPrefix(spec, "../") {
		return "", fmt.Errorf("bare specifiers are not supported; import a relative path (`./lib/helpers.js`) or `%s`", scriptStdSpecifier)
	}
	if from == scriptStdSpecifier {
		return "", errors.New("the built-in module has no relative imports")
	}
	base := filepath.Join(filepath.Dir(from), filepath.FromSlash(spec))
	candidates := []string{base}
	switch ext := filepath.Ext(base); ext {
	case ".js", ".mjs":
		// TypeScript convention: `./x.js` names `x.ts` before compilation.
		candidates = append(candidates, strings.TrimSuffix(base, ext)+map[string]string{".js": ".ts", ".mjs": ".mts"}[ext])
	case ".ts", ".mts":
	default:
		candidates = []string{base + ".js", base + ".ts"}
	}
	for _, p := range candidates {
		info, err := os.Stat(p)
		if err != nil || !info.Mode().IsRegular() {
			continue
		}
		real, err := filepath.EvalSymlinks(p)
		if err != nil {
			return "", err
		}
		if !slices.ContainsFunc(g.roots, func(r string) bool { return within(r, real) }) {
			return "", fmt.Errorf("%s is outside the rules directories (%s)", real, strings.Join(g.roots, ", "))
		}
		return real, nil
	}
	return "", fmt.Errorf("module not found: %s", candidates[0])
}

// exportNames are the names module i exports (stars expanded; the graph has no cycles).
func (g *scriptModuleGraph) exportNames(i int, memo map[int]map[string]bool) map[string]bool {
	if names, ok := memo[i]; ok {
		return names
	}
	m := g.modules[i]
	names := map[string]bool{}
	for _, e := range m.syntax.exports {
		names[e.name] = true
	}
	if len(m.syntax.defaults) > 0 {
		names["default"] = true
	}
	for k, imp := range m.syntax.imports {
		if !imp.reexport {
			continue
		}
		for _, b := range imp.bindings {
			names[b.name] = true
		}
		if imp.star {
			for name := range g.exportNames(m.targets[k], memo) {
				if name != "default" {
					names[name] = true
				}
			}
		}
	}
	memo[i] = names
	return names
}

// checkNamedImports rejects imports and re-exports of names a module does not export (an ES
// link error).
func (g *scriptModuleGraph) checkNamedImports() error {
	memo := map[int]map[string]bool{}
	for _, m := range g.modules {
		for k, imp := range m.syntax.imports {
			names := g.exportNames(m.targets[k], memo)
			for _, b := range imp.bindings {
				if b.imported != "*" && !names[b.imported] {
					return fmt.Errorf("%s: import `%s`: the module has no export `%s`", m.path, imp.spec, b.imported)
				}
			}
		}
	}
	return nil
}

// files are the module files of the graph (the inputs of cached lint results).
func (g *scriptModuleGraph) files() []string {
	var out []string
	for _, m := range g.modules {
		if m.path != scriptStdSpecifier {
			out = append(out, m.path)
		}
	}
	return out
}

// scriptStdProgram is the compiled built-in module (it imports nothing, so its program does not
// depend on the set).
var scriptStdProgram = sync.OnceValues(func() (*goja.Program, error) {
	syn, err := parseModuleSyntax(scriptStdSource)
	if err != nil {
		return nil, err
	}
	return goja.Compile(scriptStdSpecifier, syn.script(nil), true)
})

// compile compiles every module of the graph.
func (g *scriptModuleGraph) compile() error {
	for _, m := range g.modules {
		if m.path == scriptStdSpecifier {
			prog, err := scriptStdProgram()
			if err != nil {
				return fmt.Errorf("%s: %s", m.path, scriptError(err))
			}
			m.program = prog
			continue
		}
		prog, err := goja.Compile(m.path, m.syntax.script(m.targets), true)
		if err != nil {
			return fmt.Errorf("%s: %s", m.path, scriptError(err))
		}
		m.program = prog
	}
	return nil
}

// scriptModuleInstances are the evaluated modules of one goja runtime.
type scriptModuleInstances struct {
	vm       *goja.Runtime
	modules  []*scriptModule
	exports  []*goja.Object
	importFn goja.Value
}

func newScriptModuleInstances(vm *goja.Runtime, modules []*scriptModule) *scriptModuleInstances {
	m := &scriptModuleInstances{vm: vm, modules: modules, exports: make([]*goja.Object, len(modules))}
	m.importFn = vm.ToValue(func(c goja.FunctionCall) goja.Value {
		i := c.Argument(0).ToInteger()
		if i < 0 || i >= int64(len(modules)) {
			panic(vm.NewTypeError("invalid module %d", i))
		}
		o, err := m.get(int(i))
		if err != nil {
			var interrupted *goja.InterruptedError
			if errors.As(err, &interrupted) {
				panic(interrupted)
			}
			panic(vm.NewGoError(err))
		}
		return o
	})
	return m
}

// get evaluates module i on first use and returns its exports.
func (m *scriptModuleInstances) get(i int) (*goja.Object, error) {
	if o := m.exports[i]; o != nil {
		return o, nil
	}
	mod := m.modules[i]
	factory, err := m.vm.RunProgram(mod.program)
	if err != nil {
		return nil, moduleError(mod.path, err)
	}
	f, ok := goja.AssertFunction(factory)
	if !ok {
		return nil, fmt.Errorf("%s: not a module factory", mod.path)
	}
	v, err := f(goja.Undefined(), m.importFn)
	if err != nil {
		return nil, moduleError(mod.path, err)
	}
	o := v.ToObject(m.vm)
	m.exports[i] = o
	return o, nil
}

// moduleError names the module whose evaluation failed; an interrupt stays an interrupt.
func moduleError(path string, err error) error {
	var interrupted *goja.InterruptedError
	if errors.As(err, &interrupted) {
		return err
	}
	return fmt.Errorf("%s: %s", path, scriptError(err))
}
