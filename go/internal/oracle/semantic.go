package oracle

// The lint semantic model of a file, dumped node by node: the Go form of
// `ktrs-oracle semantic` (crates/ktrs_oracle/src/semantic_dump.rs).

import (
	"fmt"
	"os"
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	rsem "github.com/agatan/ktrs/go/internal/resolve/semantic"
	"github.com/agatan/ktrs/go/internal/rsdebug"
	"github.com/agatan/ktrs/go/internal/sema"
	api "github.com/agatan/ktrs/go/internal/semantic"
	"github.com/agatan/ktrs/go/internal/syntax"
)

type semanticDumper struct {
	b       api.Backend
	symbols []api.SymbolHandle
}

func escNewlines(s string) string {
	return strings.ReplaceAll(strings.ReplaceAll(s, "\\", "\\\\"), "\n", "\\n")
}

var typeTagNames = map[api.TypeKindTag]string{api.TypeClass: "class", api.TypeTypeParameter: "param", api.TypeFlexible: "flexible",
	api.TypeDefinitelyNotNull: "dnn", api.TypeIntersection: "intersection", api.TypeError: "error", api.TypeOther: "other"}

func b01(b bool) string {
	if b {
		return "1"
	}
	return "0"
}

func (d *semanticDumper) ty(t api.TypeHandle) string {
	b := d.b
	abbr := "-"
	if a, ok := b.TypeAbbreviation(t); ok {
		abbr = b.RenderType(a)
	}
	class := "-"
	if c, ok := b.TypeClass(t); ok {
		class = d.key(c)
	}
	return fmt.Sprintf("%s|%s|%s|%s|%s", b.RenderType(t), typeTagNames[b.TypeKind(t).Tag], b01(b.CanBeNull(t)), abbr, class)
}

func (d *semanticDumper) key(s api.SymbolHandle) string {
	info := d.b.SymbolInfo(s)
	return info.Kind.String() + ":" + info.ID
}

func (d *semanticDumper) sym(s api.SymbolHandle) string {
	if !slices.Contains(d.symbols, s) {
		d.symbols = append(d.symbols, s)
	}
	return d.key(s)
}

func (d *semanticDumper) owner(o api.ReceiverOwner) string {
	k := map[api.ReceiverOwnerKind]string{api.OwnerClass: "class", api.OwnerExtensionReceiverOf: "ext", api.OwnerContextParameterOf: "ctx"}[o.Kind]
	return k + ":" + d.sym(o.Symbol)
}

func (d *semanticDumper) optTy(t api.TypeHandle, ok bool) string {
	if !ok {
		return "-"
	}
	return d.b.RenderType(t)
}

func (d *semanticDumper) call(c *api.CallInfo) string {
	var args, targs []string
	for _, a := range c.Arguments {
		args = append(args, fmt.Sprintf("%d:%d:%s", a.Node, a.Parameter, b01(a.IsSpread)))
	}
	for _, t := range c.TypeArguments {
		targs = append(targs, d.b.RenderType(t))
	}
	implicit := "-"
	if c.ImplicitReceiver.Kind != 0 {
		implicit = d.owner(c.ImplicitReceiver)
	}
	recv := "-"
	if c.HasExplicitReceiver {
		recv = strconv.Itoa(int(c.ExplicitReceiver))
	}
	return fmt.Sprintf("%s %s @%d recv=%s disp=%s ext=%s args=[%s] targs=[%s] invoke=%s ret=%s implicit=%s", c.Kind, d.sym(c.Symbol), c.Node, recv,
		d.optTy(c.DispatchReceiver, c.HasDispatchReceiver), d.optTy(c.ExtensionReceiver, c.HasExtensionRecv), strings.Join(args, ","),
		strings.Join(targs, ","), b01(c.IsImplicitInvoke), d.optTy(c.ReturnType, c.HasReturnType), implicit)
}

func (d *semanticDumper) constant(v *api.ConstantValue) string {
	switch v.Kind {
	case api.ConstBool:
		return strconv.FormatBool(v.Bool)
	case api.ConstChar:
		return fmt.Sprintf("'%d'", v.Char)
	case api.ConstInt:
		return strconv.FormatInt(v.Int, 10)
	case api.ConstUInt:
		return strconv.FormatUint(v.UInt, 10) + "u"
	case api.ConstFloat:
		return string(rsdebug.AppendFloat(nil, v.Float, 64)) + "f"
	case api.ConstString:
		return "\"" + escNewlines(v.Str) + "\""
	case api.ConstNull:
		return "null"
	case api.ConstEnum:
		return v.Str + "." + v.Entry
	case api.ConstClass:
		return d.b.RenderType(v.Class) + "::class"
	case api.ConstAnnotation:
		return d.annotation(v.Annotation)
	}
	items := make([]string, len(v.Array))
	for i := range v.Array {
		items[i] = d.constant(&v.Array[i])
	}
	return "[" + strings.Join(items, ",") + "]"
}

func (d *semanticDumper) annotation(a *api.AnnotationInfo) string {
	args := make([]string, len(a.Arguments))
	for i := range a.Arguments {
		args[i] = a.Arguments[i].Name + "=" + d.constant(&a.Arguments[i].Value)
	}
	return "@" + a.FqName + "(" + strings.Join(args, ",") + ")"
}

func (d *semanticDumper) keys(hs []api.SymbolHandle) string {
	out := make([]string, len(hs))
	for i, h := range hs {
		out[i] = d.key(h)
	}
	return strings.Join(out, ",")
}

func (d *semanticDumper) symbolDetails(s api.SymbolHandle) string {
	b := d.b
	i := b.SymbolInfo(s)
	m := i.Modifiers
	var mods strings.Builder
	for _, x := range []bool{m.IsOverride, m.IsSuspend, m.IsInline, m.IsOperator, m.IsInfix, m.IsData, m.IsVar, m.IsConst, m.IsLateinit, m.IsInner,
		m.IsCompanion, m.IsExternal, m.IsExpect, m.IsActual, m.IsValue, m.IsFunInterface, m.IsStatic, m.IsVararg} {
		mods.WriteString(b01(x))
	}
	var params []string
	for _, p := range b.ValueParameters(s) {
		sym := "-"
		if p.HasSymbol {
			sym = d.key(p.Symbol)
		}
		params = append(params, fmt.Sprintf("%s:%s:%s:%s%s%s:%s", p.Name, b.RenderType(p.Ty), d.optTy(p.VarargElement, p.HasVarargElement),
			b01(p.HasDefaultValue), b01(p.IsNoinline), b01(p.IsCrossinline), sym))
	}
	var annotations []string
	for _, a := range b.Annotations(s) {
		annotations = append(annotations, d.annotation(&a))
	}
	var supertypes []string
	for _, t := range b.Supertypes(s) {
		supertypes = append(supertypes, b.RenderType(t))
	}
	acc := func(setter bool) string {
		if x, ok := b.PropertyAccessor(s, setter); ok {
			return d.key(x)
		}
		return "-"
	}
	containing := "-"
	if i.HasContainingClass {
		containing = i.ContainingClass
	}
	decl := "-"
	if n, ok := b.DeclarationNode(s); ok {
		decl = strconv.Itoa(int(n))
	}
	ret, retOK := b.ReturnType(s)
	recv, recvOK := b.ReceiverType(s)
	return fmt.Sprintf("s %s name=%s fq=%s containing=%s origin=%s vis=%s modality=%s mods=%s ext=%s stable=%s local=%s kind=%s fqn=%s visq=%s "+
		"params=[%s] ret=%s recv=%s tparams=[%s] ann=[%s] overridden=[%s] supertypes=[%s] accessors=%s/%s decl=%s members=[%s] scope=[%s]",
		d.key(s), i.Name, i.FqName, containing, i.Origin, i.Visibility, i.Modality, mods.String(), b01(i.IsExtension), b01(i.HasStableParameterNames),
		b01(i.IsLocal), b.SymbolKind(s), b.SymbolFqName(s), b.SymbolVisibility(s), strings.Join(params, ","), d.optTy(ret, retOK), d.optTy(recv, recvOK),
		d.keys(b.TypeParameters(s)), strings.Join(annotations, ","), d.keys(b.Overridden(s)), strings.Join(supertypes, ","), acc(false), acc(true), decl,
		d.keys(b.DeclaredMembers(s)), d.keys(b.MemberScopeCallables(s)))
}

// DumpSemantic is the dump of one resolved file.
func DumpSemantic(tree *syntax.Tree, b api.Backend) string {
	d := &semanticDumper{b: b}
	var out strings.Builder
	for i := 0; i < tree.Len(); i++ {
		n := syntax.NodeID(i)
		var parts []string
		if t, ok := b.ExpressionType(n); ok {
			parts = append(parts, "ty "+d.ty(t))
		}
		if c, ok := b.Call(n); ok {
			parts = append(parts, "call "+d.call(&c))
		}
		if s, ok := b.Reference(n); ok {
			parts = append(parts, "ref "+d.sym(s))
		}
		if s, ok := b.Declaration(n); ok {
			parts = append(parts, "decl "+d.sym(s))
		}
		if sc, ok := b.SmartCast(n); ok {
			parts = append(parts, fmt.Sprintf("sc %s -> %s %s", b.RenderType(sc.OriginalType), b.RenderType(sc.SmartCastType), b01(sc.IsStable)))
		}
		if o, ok := b.ThisOwner(n); ok {
			parts = append(parts, "this "+d.owner(o))
		}
		if b.IsExhaustiveWhen(n) {
			parts = append(parts, "exhaustive")
		}
		if t, ok := b.TypeReference(n); ok {
			parts = append(parts, "tref "+d.ty(t))
		}
		if b.IsPackageReference(n) {
			parts = append(parts, "package")
		}
		calls := func(name string, cs []api.CallInfo) {
			if len(cs) == 0 {
				return
			}
			s := make([]string, len(cs))
			for i := range cs {
				s[i] = d.call(&cs[i])
			}
			parts = append(parts, name+" ["+strings.Join(s, " | ")+"]")
		}
		calls("for", b.ForLoopCalls(n))
		calls("delegate", b.PropertyDelegateCalls(n))
		if len(parts) > 0 {
			fmt.Fprintf(&out, "n %d %s: %s\n", i, tree.Kind(n), strings.Join(parts, "; "))
		}
	}
	var details []string
	for _, s := range d.symbols {
		details = append(details, d.symbolDetails(s))
	}
	slices.Sort(details)
	details = slices.Compact(details)
	for _, s := range details {
		out.WriteString(s + "\n")
	}
	for _, x := range b.Diagnostics() {
		args := make([]string, len(x.Args))
		for i, a := range x.Args {
			args[i] = escNewlines(a)
		}
		fmt.Fprintf(&out, "d %s %d %d @%d [%s] %s\n", x.Factory, x.Start, x.End, x.Node, strings.Join(args, "|"), escNewlines(x.Message))
	}
	fmt.Fprintf(&out, "explicitApi %s\n", b01(b.ExplicitAPIModeActive()))
	return out.String()
}

// resolvedSingleFile resolves one file as a module (like the Rust harness's resolve_all) and
// returns its tree and semantic model.
func resolvedSingleFile(classpath []string, name, text string) (*syntax.Tree, *rsem.FileSemantic, *resolver.MemoryProject, error) {
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: name, Text: text}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle, ParserRustOracleCompat: true})
	if err != nil {
		return nil, nil, nil, fmt.Errorf("%s: %w", name, err)
	}
	resolver.RunHeaderPhasesSequential(p.Resolver)
	phase := body.CreatePhase(p.Resolver)
	if t := body.Run(phase, false); len(t.Failures) > 0 {
		panic(t.Failures[0])
	}
	file := p.Resolver.Sessions[0].Sources.Files[0].Id
	all := p.Resolver.Sink.TakeSorted()
	files := make([]sema.FileId, len(p.Trees))
	for i := range files {
		files[i] = sema.FileIdOf(i)
	}
	all = append(all, body.CollectDiagnostics(phase, files)...)
	var header []resolver.Diagnostic
	for _, d := range all {
		if d.File == file {
			header = append(header, d)
		}
	}
	tree := p.Trees[file.Idx()]
	s := rsem.New(phase, file, tree, header).WithSourceTrees(func(f sema.FileId) *syntax.Tree {
		if i := f.Idx(); i >= 0 && i < len(p.Trees) {
			return p.Trees[i]
		}
		return nil
	})
	return tree, s, p, nil
}

// SemanticOf is the semantic dump of one file as a single-file module.
func SemanticOf(classpath []string, file string) (out string, err error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return "", err
	}
	defer func() {
		if v := recover(); v != nil {
			out, err = "== "+file+"\npanic\n", &BodyPanic{File: file, Value: v}
		}
	}()
	tree, s, _, err := resolvedSingleFile(classpath, file, string(text))
	if err != nil {
		return "", err
	}
	return "== " + file + "\n" + DumpSemantic(tree, s), nil
}
