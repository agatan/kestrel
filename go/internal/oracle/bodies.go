package oracle

// The bodies dump of the body resolution differential tests (ktrs-oracle bodies): see
// crates/ktrs_oracle/src/body_dump.rs for the format.

import (
	"fmt"
	"os"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/resolve/body"
	"github.com/agatan/ktrs/go/internal/resolve/dfa"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// bodyIds are the arena ids printed in the texts of error types.
var bodyIds = regexp.MustCompile(`(TypeVariable|TypeParamId|TypeVarId|Stub)\(\d+\)`)

// otherErrorTexts are the free texts of ErrorKind::Other error types: debugging aids (the Rust
// port prints Debug forms with arena ids into some), never reported (diagnostics carry their own
// arguments). The error kind is compared, the text is not.
var otherErrorTexts = regexp.MustCompile(`Other\("(?:[^"\\]|\\.)*"\)`)

func normalizeBodies(s string) string {
	return otherErrorTexts.ReplaceAllString(bodyIds.ReplaceAllString(s, "$1(_)"), "Other(_)")
}

// rustExprKinds are the names of the Rust ExprKind variants of the Go payload types that differ.
var rustExprKinds = map[string]string{
	"TypeOperatorCall": "TypeOperator", "AnonymousFunctionExpr": "AnonymousFunction", "AnonymousObjectExpr": "AnonymousObject",
	"ResolvedQualifierExpr": "ResolvedQualifier", "ErrorExpr": "Error",
}

var rustConeKinds = [...]string{
	"Simple", "UnresolvedReference", "UnresolvedSymbol", "UnresolvedName", "VariableExpected", "InstanceAccessBeforeSuperCall",
	"InaccessibleOuterClass", "TypeParameterInQualifiedAccess", "NoCompanionObject", "LocalVariableNoTypeOrInitializer",
	"UnknownLambdaParameterType", "NotFunctionAsOperator", "TypeMismatch", "FunctionExpected", "Unsupported", "NoTypeArgumentsOnRhs",
	"ContractDescription", "AmbiguousSuper", "CallToDeprecatedOverrideOfHidden", "InvisibleSetter",
	"ResolvedToCompanionObjectWasRecentlyFixed", "Call",
}

var rustRefKinds = map[hir.RefKind]string{
	hir.RefNamed: "Named", hir.RefResolved: "Resolved", hir.RefThis: "This", hir.RefImplicitThis: "ImplicitThis", hir.RefSuper: "Super",
	hir.RefDelegateField: "DelegateField", hir.RefToSymbol: "ToSymbol", hir.RefError: "Error",
}

var callableKindNames = [...]string{"Function", "PropertyAccessor", "Constructor", "Property", "Field", "EnumEntry", "LocalVariable",
	"ValueParameter", "AnonymousFunction", "SyntheticProperty"}

var positioningNames = [...]string{"Default", "ReferencedNameByQualified", "ReferenceByQualified", "ImportLastName", "ImportAlias",
	"TypeArgumentListOrSelf", "SelectorByQualified", "ImportSegmentFromLast", "TypeArgumentListOfQualifierPart", "EqOrLastChild", "Strategy",
	"SyntaxError"}

// dumpPositioning is the Rust Debug form of a Positioning.
func dumpPositioning(p resolver.Positioning) string {
	switch p.Kind {
	case resolver.PositionImportSegmentFromLast:
		return fmt.Sprintf("ImportSegmentFromLast(%d)", p.N)
	case resolver.PositionStrategy:
		return "Strategy(" + p.Strategy.String() + ")"
	}
	return positioningNames[p.Kind]
}

func dumpCallableId(id sema.CallableId) string {
	pkg := strings.ReplaceAll(id.Package.String(), ".", "/")
	if id.Class != 0 {
		return pkg + "/" + id.Class.Relative().String() + "." + id.Name.String()
	}
	return pkg + "/" + id.Name.String()
}

func dumpType(t sema.TypeId) string {
	if t == 0 {
		return "-"
	}
	return strings.ReplaceAll(sema.RenderType(t), "\n", "\\n")
}

func dumpSource(s sema.Source) string {
	if s.Src.IsNone() {
		return "-"
	}
	var kind string
	switch s.Kind {
	case sema.SrcReal:
		kind = "r"
	case sema.SrcImplicit:
		kind = "i"
	default:
		kind = strings.ReplaceAll(s.D.String(), " ", "")
	}
	return strconv.FormatUint(uint64(s.Src), 10) + ":" + kind
}

func dumpSymbol(s hir.ResolvedSymbol) string {
	switch s.Kind {
	case hir.SymCallable:
		return callableKindNames[s.Callable.Kind()] + ":" + dumpCallableId(s.Callable.Data().Id)
	case hir.SymClass:
		return "class:" + s.Class.ClassId().String()
	}
	return "tp:" + s.TypeParam.Data().Name.String()
}

func dumpCone(b *body.ResolvedBody, id hir.ConeDiagnosticId) string {
	d := b.Cone(id)
	if d.Kind == body.ConeCall {
		return d.Call.Factory
	}
	return rustConeKinds[d.Kind]
}

func dumpCallee(b *body.ResolvedBody, r *hir.Reference) string {
	switch r.Kind {
	case hir.RefResolvedNamed:
		return dumpSymbol(r.ResolvedSymbol)
	case hir.RefResolvedError:
		return "err:" + dumpSymbol(r.ResolvedError.Symbol) + ":" + dumpCone(b, r.ResolvedError.Diagnostic)
	case hir.RefConeError:
		return "cone:" + r.Name.String() + ":" + dumpCone(b, r.ConeDiagnostic)
	case hir.RefWithCandidate:
		if r.ConeDiagnostic != 0 {
			return "cand:" + r.Name.String() + ":" + dumpCone(b, r.ConeDiagnostic)
		}
		return "cand:" + r.Name.String()
	case hir.RefBoundThis:
		t := r.BoundThis
		if !t.HasBound {
			return "this:-"
		}
		switch t.Bound.Kind {
		case hir.ThisClass:
			return "this:class:" + t.Bound.Class.ClassId().String()
		case hir.ThisExtensionReceiver:
			return "this:ext:" + dumpCallableId(t.Bound.Callable.Data().Id)
		}
		return fmt.Sprintf("this:ctx:%s:%d", dumpCallableId(t.Bound.Callable.Data().Id), t.Bound.Index)
	case hir.RefNamed:
		return "named:" + r.Name.String()
	}
	return rustRefKinds[r.Kind]
}

func exprKindName(k hir.ExprKind) string {
	n := strings.TrimPrefix(fmt.Sprintf("%T", k), "*hir.")
	if r, ok := rustExprKinds[n]; ok {
		return r
	}
	return n
}

func exprCallee(b *body.ResolvedBody, e sema.ExprId) string {
	var r *hir.Reference
	switch k := b.Arena.Expr(e).Kind.(type) {
	case *hir.QualifiedAccess:
		r = &k.Callee
	case *hir.Call:
		r = &k.Callee
	case *hir.CallableReference:
		r = &k.Callee
	case *hir.ComponentCall:
		r = &k.Callee
	case *hir.DelegatedConstructorCall:
		r = &k.Callee
	case *hir.AnnotationCall:
		if k.Resolved != nil {
			r = &k.Resolved.Callee
		}
	default:
		if x, ok := b.SyntheticCallees[e]; ok {
			r = &x
		}
	}
	if r == nil {
		return "-"
	}
	return dumpCallee(b, r)
}

func dumpBody(sb *strings.Builder, b *body.ResolvedBody) {
	fmt.Fprintf(sb, "# body %d\n", b.Body.Idx())
	var exprs []sema.ExprId
	var decls []sema.DeclId
	body.WalkWithDeclarations(&b.Arena, b.Root, func(e sema.ExprId) { exprs = append(exprs, e) }, func(d sema.DeclId) { decls = append(decls, d) })
	for _, e := range exprs {
		x := b.Arena.Expr(e)
		fmt.Fprintf(sb, "e %s %s %s %s\n", exprKindName(x.Kind), dumpSource(x.Source), dumpType(x.Ty), exprCallee(b, e))
	}
	for _, d := range decls {
		if i := d.Idx(); i < len(b.DeclSymbols) && b.DeclSymbols[i].Kind == body.LocalCallable {
			t, _ := b.DeclSymbols[i].Callable.Data().ReturnType.Get()
			fmt.Fprintf(sb, "d %s %s\n", b.Arena.Decl(d).Name, dumpType(t))
		}
	}
}

// BodyPanic is a panic of body resolution (rendered as panic in the dump).
type BodyPanic struct {
	File  string
	Value any
}

func (p *BodyPanic) Error() string { return fmt.Sprintf("%s: panic: %v", p.File, p.Value) }

func runBodiesRecovering(p *resolver.MemoryProject) (phase *body.Phase, panicked any) {
	defer func() {
		if v := recover(); v != nil {
			panicked = v
		}
	}()
	resolver.RunHeaderPhasesSequential(p.Resolver)
	phase = body.CreatePhase(p.Resolver)
	t := body.Run(phase, false)
	if len(t.Failures) > 0 {
		return nil, t.Failures[0]
	}
	return phase, nil
}

// BodiesOf renders the body resolution of one file as a single-file module.
func BodiesOf(classpath []string, file string) (string, error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return "", err
	}
	var sb strings.Builder
	sb.WriteString("== " + file + "\n")
	m := resolver.MemoryModule{Name: "m", Files: []resolver.MemoryFile{{Name: file, Text: string(text)}}, Language: resolver.DefaultLanguageVersionSettings()}
	p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle, ParserRustOracleCompat: true})
	if err != nil {
		return "", fmt.Errorf("%s: %w", file, err)
	}
	phase, panicked := runBodiesRecovering(p)
	if panicked != nil {
		sb.WriteString("panic\n")
		return sb.String(), &BodyPanic{File: file, Value: panicked}
	}
	s := p.Resolver.Sessions[0]
	fileId := s.Sources.Files[0].Id
	for i, d := range s.Sources.FileSymbols[0].DeclSymbols {
		if d.Kind == resolver.DeclCallable {
			if t, ok := d.Callable.Data().ReturnType.Get(); ok {
				fmt.Fprintf(&sb, "decl %d %s\n", i, dumpType(t))
			}
		}
	}
	bodies := slices.Clone(phase.FileResults(fileId))
	slices.SortFunc(bodies, func(a, b *body.ResolvedBody) int { return int(a.Body) - int(b.Body) })
	for _, b := range bodies {
		dumpBody(&sb, b)
	}
	sb.WriteString("diagnostics\n")
	tree := p.Trees[fileId.Idx()]
	for _, d := range body.CollectDiagnostics(phase, []sema.FileId{fileId}) {
		sb.WriteString(diagnosticLine(d, tree))
	}
	dumpCfa(&sb, phase, fileId, s.Sources.Files[0], tree)
	return sb.String(), nil
}

// diagnosticLine is `<factory> <source> <positioning> <severity> [args] @<range>` (`@-`: not
// shown, the element ends in a syntax error or has no source).
func diagnosticLine(d resolver.Diagnostic, tree *syntax.Tree) string {
	args := make([]string, len(d.Args))
	for i, a := range d.Args {
		args[i] = escapeArg(a)
	}
	r := "-"
	if a, b, ok := d.Range(tree); ok {
		r = fmt.Sprintf("%d-%d", a, b)
	}
	return fmt.Sprintf("%s %s %s %s [%s] @%s\n", d.Factory, dumpSource(d.Source), dumpPositioning(d.Positioning), severityNames[d.Severity], strings.Join(args, "|"), r)
}

// dumpCfa is the cfa section: the diagnostics of the control-flow analyses (sorted, without
// duplicates), then the initialization facts of the file's top-level properties and of its
// non-local classes: `init <owner> [<definitely assigned>] <dead end>`.
func dumpCfa(sb *strings.Builder, phase *body.Phase, fileId sema.FileId, file *hir.File, tree *syntax.Tree) {
	sb.WriteString("cfa\n")
	var lines []string
	for _, d := range phase.CfaDiagnostics(fileId) {
		lines = append(lines, diagnosticLine(d, tree))
	}
	slices.Sort(lines)
	for _, l := range slices.Compact(lines) {
		sb.WriteString(l)
	}
	type owner struct {
		name  string
		owner body.InitializationOwner
	}
	owners := []owner{{"file", body.InitializationOwner{IsFile: true}}}
	for i := range file.Arena.Decls {
		if _, ok := file.Arena.Decls[i].Kind.(*hir.ClassDecl); ok {
			owners = append(owners, owner{fmt.Sprintf("class %d", i), body.InitializationOwner{Class: dfa.DeclKey{Decl: sema.DeclId(i + 1)}}})
		}
	}
	for _, o := range owners {
		facts, ok := phase.PropertyInitialization(fileId, o.owner)
		if !ok {
			continue
		}
		assigned := make([]string, len(facts.DefinitelyAssigned))
		for i, d := range facts.DefinitelyAssigned {
			assigned[i] = fmt.Sprint(d.Idx())
		}
		deadEnd := "-"
		switch facts.DeadEnd {
		case body.DeadEndEnter:
			deadEnd = "enter"
		case body.DeadEndAfter:
			deadEnd = fmt.Sprintf("after %d", facts.After.Idx())
		}
		fmt.Fprintf(sb, "init %s [%s] %s\n", o.name, strings.Join(assigned, ","), deadEnd)
	}
}

// CompareBodies dumps the files in Go and in the Rust oracle: the number of blocks, the
// mismatching blocks (Go, Rust) by header, the Go panics and the time of each side.
func CompareBodies(oracle, dir string, classpath, files []string) (int, map[string][2]string, []*BodyPanic, [2]time.Duration, error) {
	var times [2]time.Duration
	var sb strings.Builder
	var panics []*BodyPanic
	t0 := time.Now()
	for _, f := range files {
		s, err := BodiesOf(classpath, f)
		if p, ok := err.(*BodyPanic); ok {
			panics = append(panics, p)
		} else if err != nil {
			return 0, nil, nil, times, err
		}
		sb.WriteString(s)
	}
	times[0] = time.Since(t0)
	cp, err := writeLines(dir, "bodies-classpath.txt", classpath)
	if err != nil {
		return 0, nil, nil, times, err
	}
	fl, err := writeLines(dir, "bodies-files.txt", files)
	if err != nil {
		return 0, nil, nil, times, err
	}
	t1 := time.Now()
	out, err := run(oracle, "bodies", cp, fl)
	if err != nil {
		return 0, nil, nil, times, fmt.Errorf("bodies: %w", err)
	}
	times[1] = time.Since(t1)
	goBlocks, rust := splitLibraryDump(normalizeBodies(sb.String())), splitLibraryDump(normalizeBodies(normalizeRustHeaderDump(string(out))))
	bad := map[string][2]string{}
	for k, g := range goBlocks {
		// The Rust port panics on a few inputs that Go resolves (R17 of docs/GO_REWRITE.md): no
		// oracle there.
		if rust[k] == "== "+k+"\npanic\n" && !strings.HasSuffix(g, "\npanic\n") {
			continue
		}
		if rust[k] != g {
			bad[k] = [2]string{g, rust[k]}
		}
	}
	for k, r := range rust {
		if _, ok := goBlocks[k]; !ok {
			bad[k] = [2]string{"", r}
		}
	}
	return len(goBlocks), bad, panics, times, nil
}

// BodiesBench is the Go side of ktrs-oracle bench bodies: the files as one module; per iteration a
// fresh project, the header phases (not timed), then STATUS, IMPLICIT_TYPES and BODY_RESOLVE
// (timed). It returns the expressions of the module's bodies, the time per iteration and the
// failures of the last iteration.
func BodiesBench(classpath, files []string, iters int, parallel bool) (int, time.Duration, []body.FileFailure, error) {
	var mf []resolver.MemoryFile
	for _, f := range files {
		text, err := os.ReadFile(f)
		if err != nil {
			return 0, 0, nil, err
		}
		mf = append(mf, resolver.MemoryFile{Name: f, Text: string(text)})
	}
	var total time.Duration
	exprs := 0
	var failures []body.FileFailure
	for i := 0; i < iters; i++ {
		m := resolver.MemoryModule{Name: "m", Files: mf, Language: resolver.DefaultLanguageVersionSettings()}
		p, err := resolver.BuildMemoryProject([]resolver.MemoryModule{m}, classpath, resolver.HarnessOptions{Compiler: metadata.RustOracle, ParserRustOracleCompat: true})
		if err != nil {
			return 0, 0, nil, err
		}
		resolver.RunHeaderPhasesSequential(p.Resolver)
		exprs = 0
		for _, f := range p.Resolver.Sessions[0].Sources.Files {
			for j := range f.Bodies {
				exprs += len(f.Bodies[j].Exprs)
			}
		}
		t := time.Now()
		phase := body.CreatePhase(p.Resolver)
		timings := body.Run(phase, parallel)
		total += time.Since(t)
		failures = timings.Failures
	}
	return exprs, total / time.Duration(max(iters, 1)), failures, nil
}
