package checkers

// Port of the diagnostic collector (AbstractDiagnosticCollectorVisitor,
// CheckerRunningDiagnosticCollectorVisitor) via crates/ktrs_resolve/src/checkers/collector.rs:
// visits a file and runs the checkers on every element. Non-local declarations and header type
// refs come from the file arena (their resolved types from the symbols, see headertypes.go);
// executable code from the resolved body arenas.
//

import (
	"slices"

	"github.com/agatan/ktrs/internal/hir"
	"github.com/agatan/ktrs/internal/perfcount"
	"github.com/agatan/ktrs/internal/resolve/body"
	"github.com/agatan/ktrs/internal/resolve/calls"
	"github.com/agatan/ktrs/internal/resolve/resolver"
	"github.com/agatan/ktrs/internal/sema"
	"github.com/agatan/ktrs/internal/slab"
	"github.com/agatan/ktrs/internal/syntax"
)

type collector struct {
	ctx      *Context
	checkers *Checkers
	reporter *Reporter
	// calls, when set, numbers the checker calls (see callLog).
	calls *callLog
	// contractCall is the leading `contract { }` call of the body being visited
	// (FirContractCallBlock), by arena and expression: visited with isContractBody
	// (insideContractBody).
	contractCall    callOrAssignment
	hasContractCall bool
	// exprNodes backs the node of every visited expression (checkers take its address).
	exprNodes slab.Slab[ExprNode]
}

// FileInput is one file to check.
type FileInput struct {
	R       *resolver.Resolver
	Session sema.SessionId
	// FileIdx is the index of the file in its session.
	FileIdx  uint32
	Tree     *syntax.Tree
	Bodies   BodyResults
	Settings *DiagnosticSettings
}

// CheckFile runs checkers over a file (CheckerRunningDiagnosticCollectorVisitor over FirFile),
// then adds the diagnostics of the control-flow analyses (they ran while the bodies were
// resolved) and the syntax errors (reported by kotlinc while it parses the file). The result
// is unfiltered: see FinishFile.
func CheckFile(in FileInput, checkers *Checkers) []resolver.Diagnostic {
	return checkFile(in, checkers, nil)
}

func checkFile(in FileInput, checkers *Checkers, calls *callLog) []resolver.Diagnostic {
	out := checkersOnly(in, checkers, calls)
	if p := in.Bodies.Phase(); p != nil {
		out = append(out, p.CfaDiagnostics(in.R.Session(in.Session).File(in.FileIdx).Id)...)
	}
	if in.Tree != nil {
		out = append(out, SyntaxErrors(in.R.Session(in.Session).File(in.FileIdx).Id, in.Tree)...)
	}
	return out
}

// CheckFileSettingsIndependent is the JVM checkers' output for a file of phase (unfiltered,
// see FinishFile), recorded in the phase and reused by later runs of the file with settings it
// is valid for: those of the recording run (the checkers read nothing else of them, see
// checkerKey) and, when that run took no settings-dependent branch, the default settings too
// (the lint semantic view checks with them after the type check). When some checker calls did
// take one, a run with the default settings reruns only those calls and splices their output
// into the recorded one (defaultPatch). A run with the default settings first is not reused by
// a type check with other settings. The result is the caller's to change.
func CheckFileSettingsIndependent(phase *body.Phase, in FileInput) []resolver.Diagnostic {
	file := in.R.Session(in.Session).File(in.FileIdx).Id
	settings := in.Settings
	if settings == nil {
		settings = DefaultDiagnosticSettings
	}
	key := settings.checkerKey()
	if recorded, ok := phase.CheckerDiagnostics(file, key); ok {
		return slices.Clone(recorded)
	}
	def := DefaultDiagnosticSettings.checkerKey()
	if key == def {
		if ds, ok := patchedForDefault(phase, in, file); ok {
			return ds
		}
	}
	calls := &callLog{}
	in.Settings = settings.observingDependence(&calls.dependent)
	ds := checkFile(in, JVM, calls)
	unattributed := calls.unattributed || calls.dependent
	dependent := unattributed || len(calls.dependentRuns) > 0
	validFor := []string{key}
	if !dependent && key != def {
		validFor = append(validFor, def)
	}
	var patch *defaultPatch
	if dependent && !unattributed && key != def {
		patch = &defaultPatch{checkers: len(calls.diagnostics), calls: calls.diagnostics, dependent: calls.dependentRuns, total: calls.seq}
	}
	phase.RecordCheckerDiagnostics(file, slices.Clone(ds), patch, validFor...)
	return ds
}

// defaultPatch turns a recorded checker output into the default settings' one: the first
// checkers diagnostics of the record are the checkers', made by the calls of calls; the calls
// of dependent took a branch the default settings would not have.
type defaultPatch struct {
	checkers  int
	calls     []int32
	dependent []int32
	// total is the number of checker calls of the recording run.
	total int32
}

// patchedForDefault is the default settings' checker output of a file from a recorded run with
// other settings: the calls that took a settings-dependent branch are run again (a call runs
// as in the recording until a branch that differs, so the others give the same diagnostics),
// and their diagnostics replace theirs, in call order.
func patchedForDefault(phase *body.Phase, in FileInput, file sema.FileId) ([]resolver.Diagnostic, bool) {
	recorded, extra, ok := phase.CheckerRecord(file)
	patch, isPatch := extra.(*defaultPatch)
	if !ok || !isPatch || patch == nil {
		return nil, false
	}
	replay := &callLog{replay: true, only: patch.dependent}
	in.Settings = DefaultDiagnosticSettings
	again := checkersOnly(in, JVM, replay)
	if len(replay.only) != 0 || replay.seq != patch.total {
		// The replay did not visit the calls of the recording (it cannot, the visit depends on
		// nothing of the settings; this guards that): the checkers run in full instead.
		return checkFile(in, JVM, nil), true
	}
	rerun := make(map[int32]bool, len(patch.dependent))
	for _, c := range patch.dependent {
		rerun[c] = true
	}
	out := make([]resolver.Diagnostic, 0, len(recorded)+len(again))
	i, j := 0, 0
	for i < patch.checkers || j < len(again) {
		if i < patch.checkers && rerun[patch.calls[i]] {
			i++
			continue
		}
		if j < len(again) && (i >= patch.checkers || replay.diagnostics[j] < patch.calls[i]) {
			out = append(out, again[j])
			j++
		} else {
			out = append(out, recorded[i])
			i++
		}
	}
	return append(out, recorded[patch.checkers:]...), true
}

// CheckFileCheckersOnly is the output of the checkers alone.
func CheckFileCheckersOnly(in FileInput, checkers *Checkers) []resolver.Diagnostic {
	return checkersOnly(in, checkers, nil)
}

func checkersOnly(in FileInput, checkers *Checkers, calls *callLog) []resolver.Diagnostic {
	s := in.R.Session(in.Session)
	file := s.File(in.FileIdx)
	ctx := &Context{R: in.R, Session: in.Session, File: file, FileIdx: in.FileIdx, FileSymbols: &s.Sources.FileSymbols[in.FileIdx], Bodies: in.Bodies, Tree: in.Tree, Settings: in.Settings}
	if ctx.Settings == nil {
		ctx.Settings = DefaultDiagnosticSettings
	}
	c := &collector{ctx: ctx, checkers: checkers, reporter: &Reporter{File: file.Id}, calls: calls}
	c.visitFile()
	return c.reporter.Diagnostics
}

// SyntaxErrors are the SYNTAX diagnostics of a tree.
func SyntaxErrors(file sema.FileId, tree *syntax.Tree) []resolver.Diagnostic {
	var out []resolver.Diagnostic
	tree.Errors(func(n syntax.NodeID, msg string) {
		arg := ""
		if msg != "" {
			arg = ": " + msg
		}
		out = append(out, resolver.ErrorDiagnostic(file, sema.RealSource(sema.Src(n)), resolver.Position(resolver.PositionSyntaxError), "SYNTAX", arg))
	})
	return out
}

// run1 runs one checker call as the loops below do (numbered when calls is set).
func (c *collector) run1(call func()) {
	if c.calls == nil {
		call()
	} else if c.calls.begin() {
		call()
		c.calls.end(c.reporter)
	}
}

func (c *collector) runDecl(list []DeclarationChecker, d *DeclNode) {
	for _, f := range list {
		if perfcount.On {
			timed(f, func() { c.run1(func() { f(c.ctx, d, c.reporter) }) })
			continue
		}
		if c.calls == nil {
			f(c.ctx, d, c.reporter)
		} else if c.calls.begin() {
			f(c.ctx, d, c.reporter)
			c.calls.end(c.reporter)
		}
	}
}

func (c *collector) runExpr(list []ExpressionChecker, e *ExprNode) {
	for _, f := range list {
		if perfcount.On {
			timed(f, func() { c.run1(func() { f(c.ctx, e, c.reporter) }) })
			continue
		}
		if c.calls == nil {
			f(c.ctx, e, c.reporter)
		} else if c.calls.begin() {
			f(c.ctx, e, c.reporter)
			c.calls.end(c.reporter)
		}
	}
}

func (c *collector) runTypeRef(t *TypeRefNode) {
	for _, f := range c.checkers.Types.TypeRef {
		if perfcount.On {
			timed(f, func() { c.run1(func() { f(c.ctx, t, c.reporter) }) })
			continue
		}
		if c.calls == nil {
			f(c.ctx, t, c.reporter)
		} else if c.calls.begin() {
			f(c.ctx, t, c.reporter)
			c.calls.end(c.reporter)
		}
	}
}

// callLog numbers the checker calls of a file run in visiting order. A recording run notes
// the call of every reported diagnostic and the calls that took a settings-dependent branch
// (their settings observe dependence into dependent); a replay runs only the calls of only.
type callLog struct {
	seq int32
	// dependent is set by the settings when the current call takes a settings-dependent branch.
	dependent bool
	// unattributed: a settings-dependent branch was taken outside a checker call.
	unattributed bool
	// diagnostics are the calls of the reported diagnostics, in order.
	diagnostics   []int32
	dependentRuns []int32
	replay        bool
	only          []int32
}

func (l *callLog) begin() bool {
	seq := l.seq
	l.seq++
	if l.replay {
		if len(l.only) == 0 || l.only[0] != seq {
			return false
		}
		l.only = l.only[1:]
	}
	if l.dependent {
		l.unattributed = true
	}
	return true
}

// end follows a call begin let run: r holds the diagnostics so far.
func (l *callLog) end(r *Reporter) {
	seq := l.seq - 1
	for range len(r.Diagnostics) - len(l.diagnostics) {
		l.diagnostics = append(l.diagnostics, seq)
	}
	if l.dependent {
		l.dependentRuns = append(l.dependentRuns, seq)
		l.dependent = false
	}
}

// visitFile is visitFile.
func (c *collector) visitFile() {
	file := c.ctx.File
	for _, f := range c.checkers.Declarations.File {
		if c.calls == nil {
			f(c.ctx, c.reporter)
		} else if c.calls.begin() {
			f(c.ctx, c.reporter)
			c.calls.end(c.reporter)
		}
	}
	a := Arena{A: &file.Arena}
	for _, x := range file.FileAnnotations {
		c.visitExpr(a, x)
	}
	for _, d := range file.Declarations {
		c.visitDecl(a, d)
	}
}

func (c *collector) checkDeclaration(d *DeclNode) {
	dc := &c.checkers.Declarations
	c.runDecl(dc.Basic, d)
	switch k := d.Decl.Kind.(type) {
	case *hir.ClassDecl:
		c.runDecl(dc.ClassLike, d)
		c.runDecl(dc.Class, d)
		if k.IsAnonymousObject {
			c.runDecl(dc.AnonymousObject, d)
		} else {
			c.runDecl(dc.RegularClass, d)
		}
	case *hir.TypeAliasDecl:
		c.runDecl(dc.ClassLike, d)
		c.runDecl(dc.TypeAlias, d)
	case *hir.FunctionDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.Function, d)
		c.runDecl(dc.SimpleFunction, d)
	case *hir.ConstructorDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.Function, d)
		c.runDecl(dc.Constructor, d)
	case *hir.PropertyDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.Property, d)
	case *hir.AccessorDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.Function, d)
		c.runDecl(dc.PropertyAccessor, d)
	case *hir.BackingFieldDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.BackingField, d)
	case *hir.FieldDecl:
		c.runDecl(dc.Callable, d)
	case *hir.ValueParameterDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.ValueParameter, d)
	case *hir.TypeParameterDecl:
		c.runDecl(dc.TypeParameter, d)
	case *hir.EnumEntryDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.EnumEntry, d)
	case *hir.AnonymousInitializerDecl:
		c.runDecl(dc.AnonymousInitializer, d)
	case *hir.AnonymousFunctionDecl:
		c.runDecl(dc.Callable, d)
		c.runDecl(dc.Function, d)
		c.runDecl(dc.AnonymousFunction, d)
	case *hir.DanglingModifierListDecl:
	}
}

func isInline(s sema.CallableSymbol) bool {
	st, ok := s.Data().Status.Get()
	return ok && st.Has(sema.StatusInline)
}

// visitDecl is visitWithDeclaration: checks the declaration, then visits its children with the
// declaration on the context stack.
func (c *collector) visitDecl(a Arena, id sema.DeclId) {
	decl := a.Decl(id)
	symbol := c.ctx.SymbolOf(a, id)
	node := &DeclNode{a, id, decl, symbol}
	c.checkDeclaration(node)
	c.ctx.ContainingDeclarations = append(c.ctx.ContainingDeclarations, Containing{a, id, decl, symbol})
	callable, isCallable := node.Callable()
	savedInline, savedSuppressed := c.ctx.InlineFunction, c.ctx.InlineBodySuppressed
	if isCallable && isInline(callable) {
		c.ctx.InlineFunction, c.ctx.InlineBodySuppressed = callable, false
	}
	for _, x := range decl.Annotations {
		c.visitExpr(a, x)
	}
	var signature *sema.Signature
	var returnType sema.TypeId
	if isCallable {
		if s, ok := callable.Data().Signature.Get(); ok {
			signature = s
		}
		returnType, _ = callable.Data().ReturnType.Get()
	}
	receiver := func() sema.TypeId {
		if signature == nil {
			return 0
		}
		return signature.Receiver
	}
	contextParameters := func() []sema.ValueParam {
		if signature == nil {
			return nil
		}
		return signature.ContextParameters
	}
	valueParameters := func() []sema.ValueParam {
		if signature == nil {
			return nil
		}
		return signature.ValueParameters
	}
	switch k := decl.Kind.(type) {
	case *hir.ClassDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		for _, p := range k.ContextParameters {
			c.visitDecl(a, p)
		}
		var supertypes []sema.TypeId
		if class, ok := node.Class(); ok {
			if s, ok := class.Data().Supertypes.Get(); ok && len(s) == len(k.SuperTypes) {
				supertypes = s
			}
		}
		for i, t := range k.SuperTypes {
			var ty sema.TypeId
			if supertypes != nil {
				ty = supertypes[i]
			}
			c.visitTypeRef(a, t, ty)
		}
		for _, m := range k.Declarations {
			c.visitDecl(a, m)
		}
	case *hir.TypeAliasDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		var ty sema.TypeId
		if class, ok := node.Class(); ok {
			ty, _ = class.Data().AliasExpansion.Get()
		}
		c.visitTypeRef(a, k.Expanded, ty)
	case *hir.FunctionDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		if k.Receiver != nil {
			for _, x := range k.Receiver.Annotations {
				c.visitExpr(a, x)
			}
			c.visitTypeRef(a, k.Receiver.TypeRef, receiver())
		}
		c.visitParameters(a, k.ContextParameters, contextParameters(), signature != nil, false)
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil, false)
		c.visitTypeRef(a, k.ReturnType, returnType)
		if k.Body != nil {
			c.visitBody(a, *k.Body, contractCallBlock(c.ctx, a, symbol, k.Contract))
		}
	case *hir.ConstructorDecl:
		c.visitParameters(a, k.ContextParameters, contextParameters(), signature != nil, false)
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil, false)
		if k.DelegatedCall != nil {
			c.visitCode(a, *k.DelegatedCall)
		}
		if k.Body != nil {
			c.visitBody(a, *k.Body, contractCallBlock(c.ctx, a, symbol, k.Contract))
		}
	case *hir.PropertyDecl:
		for _, p := range k.TypeParameters {
			c.visitDecl(a, p)
		}
		if k.Receiver != nil {
			for _, x := range k.Receiver.Annotations {
				c.visitExpr(a, x)
			}
			c.visitTypeRef(a, k.Receiver.TypeRef, receiver())
		}
		c.visitParameters(a, k.ContextParameters, contextParameters(), signature != nil, false)
		// A property from a constructor parameter shares the parameter's type ref, which the
		// parameter visits.
		if k.FromParameter == 0 {
			c.visitTypeRef(a, k.ReturnType, returnType)
		}
		if k.Initializer != nil {
			c.visitCode(a, *k.Initializer)
		}
		if k.Delegate != nil {
			c.visitCode(a, *k.Delegate)
		}
		for _, x := range [...]sema.DeclId{k.Getter, k.Setter, k.BackingField} {
			if x != 0 {
				c.visitDecl(a, x)
			}
		}
	case *hir.AccessorDecl:
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil, false)
		if !k.IsDefault {
			c.visitTypeRef(a, k.ReturnType, returnType)
		}
		if k.Body != nil {
			c.visitBody(a, *k.Body, contractCallBlock(c.ctx, a, symbol, k.Contract))
		}
	case *hir.BackingFieldDecl:
		if k.Initializer != nil {
			c.visitCode(a, *k.Initializer)
		}
	case *hir.FieldDecl:
		// The returnTypeRef of a delegate field is the super type ref it was built from.
		if n := len(c.ctx.ContainingDeclarations); n > 1 {
			if class, ok := c.ctx.ContainingDeclarations[n-2].Decl.Kind.(*hir.ClassDecl); ok {
				for _, df := range class.DelegateFields {
					if df.Field == id && int(df.Index) < len(class.SuperTypes) {
						c.visitSharedSuperTypeRef(int(df.Index))
					}
				}
			}
		}
		c.visitCode(a, k.Initializer)
	case *hir.ValueParameterDecl:
		if k.DefaultValue != nil {
			// shouldSuppressInlineContextAt: a lambda that is the default value of a noinline
			// parameter is not part of the inline function's body.
			suppress := false
			if k.IsNoinline {
				if root, ok := codeRoot(c.ctx, a, *k.DefaultValue); ok {
					_, suppress = root.Expr.Kind.(*hir.AnonymousFunctionExpr)
				}
			}
			saved := c.ctx.InlineBodySuppressed
			c.ctx.InlineBodySuppressed = saved || suppress
			c.visitCode(a, *k.DefaultValue)
			c.ctx.InlineBodySuppressed = saved
		}
	case *hir.TypeParameterDecl:
		var bounds []sema.TypeId
		if symbol.Kind == resolver.DeclTypeParameter {
			if bs, ok := symbol.Param.Data().Bounds.Get(); ok && len(bs) == len(k.Bounds) {
				bounds = bs
			}
		}
		for i, b := range k.Bounds {
			var ty sema.TypeId
			if bounds != nil {
				ty = bounds[i]
			}
			c.visitTypeRef(a, b, ty)
		}
	case *hir.EnumEntryDecl:
		if k.Initializer != nil {
			c.visitCode(a, *k.Initializer)
		}
	case *hir.AnonymousInitializerDecl:
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.AnonymousFunctionDecl:
		implicitReceiver := k.Receiver == nil
		if k.Receiver != nil {
			_, implicitReceiver = a.TypeRef(k.Receiver.TypeRef).Kind.(*hir.ImplicitTypeRef)
			c.visitTypeRef(a, k.Receiver.TypeRef, receiver())
		}
		if implicitReceiver && k.IsLambda && k.Resolved != nil {
			// The receiver parameter resolution gives a lambda with an extension function type:
			// its resolved type ref has the lambda's source (LambdaReceiver).
			if t, ok := calls.FunctionReceiverType(c.ctx.Types(), k.Resolved.FunctionType); ok && t != 0 {
				c.visitResolvedTypeRef(a, &hir.TypeRef{Source: decl.Source.WithKind(sema.DLambdaReceiver), Kind: &hir.ResolvedTypeRef{Type: t}, Ty: t})
			}
		}
		c.visitParameters(a, k.ValueParameters, valueParameters(), signature != nil, k.IsLambda)
		c.visitTypeRef(a, k.ReturnType, returnType)
		// An anonymous function without a declared return type gets a resolved return type ref
		// with its own source (ImplicitFunctionReturnType).
		// The type ref of an expected return type the lambda was analyzed with has an
		// ImplicitTypeRef source, which is not checked; the results writer replaces it when the
		// final type differs.
		replaced := k.Resolved == nil || k.Resolved.AnalyzedReturnType == 0 || k.Resolved.AnalyzedReturnType != returnType
		if _, implicit := a.TypeRef(k.ReturnType).Kind.(*hir.ImplicitTypeRef); implicit && returnType != 0 && replaced {
			c.visitResolvedTypeRef(a, &hir.TypeRef{Source: decl.Source.WithKind(sema.DImplicitFunctionReturnType), Kind: &hir.ResolvedTypeRef{Type: returnType}, Ty: returnType})
		}
		if k.Body != nil {
			c.visitCode(a, *k.Body)
		}
	case *hir.DanglingModifierListDecl:
		for _, p := range k.ContextParameters {
			c.visitDecl(a, p)
		}
	}
	c.ctx.InlineFunction, c.ctx.InlineBodySuppressed = savedInline, savedSuppressed
	c.ctx.ContainingDeclarations = c.ctx.ContainingDeclarations[:len(c.ctx.ContainingDeclarations)-1]
}

// visitParameters visits value parameters with their declared types from the owner's
// signature (header parameters have no symbol of their own).
func (c *collector) visitParameters(a Arena, params []sema.DeclId, signature []sema.ValueParam, hasSignature, lambda bool) {
	for i, p := range params {
		c.visitDecl(a, p)
		vp, ok := a.Decl(p).Kind.(*hir.ValueParameterDecl)
		if !ok {
			continue
		}
		var ty sema.TypeId
		if hasSignature && i < len(signature) {
			ty = signature[i].Type
			if e := signature[i].VarargElement; e != 0 {
				ty = e
			}
		}
		symbol := c.ctx.SymbolOf(a, p)
		c.ctx.ContainingDeclarations = append(c.ctx.ContainingDeclarations, Containing{a, p, a.Decl(p), symbol})
		c.visitTypeRef(a, vp.TypeRef, ty)
		// A lambda parameter without a declared type, and the `it` parameter resolution creates,
		// get a resolved type ref with the parameter's source
		// (ImplicitReturnTypeOfLambdaValueParameter).
		tr := a.TypeRef(vp.TypeRef)
		_, implicit := tr.Kind.(*hir.ImplicitTypeRef)
		if _, created := tr.Kind.(*hir.ResolvedTypeRef); created && tr.Source.Src.IsNone() {
			implicit = true
		}
		if implicit && lambda && symbol.Kind == resolver.DeclCallable {
			if t, ok := symbol.Callable.Data().ReturnType.Get(); ok && t != 0 {
				source := a.Decl(p).Source.WithKind(sema.DImplicitReturnTypeOfLambdaValueParameter)
				c.visitResolvedTypeRef(a, &hir.TypeRef{Source: source, Kind: &hir.ResolvedTypeRef{Type: t}, Ty: t})
			}
		}
		c.ctx.ContainingDeclarations = c.ctx.ContainingDeclarations[:len(c.ctx.ContainingDeclarations)-1]
	}
}

// codeRoot is the root expression of code: in the resolved arena of a non-local body, or in the
// arena being visited.
func codeRoot(ctx *Context, a Arena, code hir.Code) (ExprNode, bool) {
	if !a.IsFile() {
		return newExprNode(a, code.Root), true
	}
	b, root, ok := ctx.Bodies.Resolved(code.Body)
	if !ok {
		return ExprNode{}, false
	}
	return newExprNode(Arena{A: b, Body: code.Body}, root), true
}

// visitBody is visitCode for the body of a function, constructor or accessor: a legacy
// `contract { }` call is its first statement (the FirContractCallBlock of raw FIR).
func (c *collector) visitBody(a Arena, code hir.Code, contract *hir.ContractDescription) {
	saved, savedHas := c.contractCall, c.hasContractCall
	c.hasContractCall = false
	if contract != nil {
		if root, ok := codeRoot(c.ctx, a, code); ok {
			if b, ok := root.Expr.Kind.(*hir.Block); ok && len(b.Statements) > 0 && !b.Statements[0].IsDecl {
				c.contractCall, c.hasContractCall = callOrAssignment{root.Arena.Body, b.Statements[0].Expr}, true
			}
		}
	}
	c.visitCode(a, code)
	c.contractCall, c.hasContractCall = saved, savedHas
}

// visitCode visits executable code: the resolved arena of a non-local body, or code of a local
// declaration inside the arena being visited.
func (c *collector) visitCode(a Arena, code hir.Code) {
	if !a.IsFile() {
		c.visitExpr(a, code.Root)
		return
	}
	if b, root, ok := c.ctx.Bodies.Resolved(code.Body); ok {
		c.visitRoot(Arena{A: b, Body: code.Body}, root)
	}
}

// ------------------------------------------------------------------------------ types

func (c *collector) visitTypeRef(a Arena, id sema.TypeRefId, headerType sema.TypeId) {
	c.visitTypeRefIn(a, id, headerType, false, false)
}

func (c *collector) visitTypeRefIn(a Arena, id sema.TypeRefId, headerType sema.TypeId, nested, expressionTypeArgument bool) {
	tr := a.TypeRef(id)
	switch tr.Kind.(type) {
	case *hir.ImplicitTypeRef, *hir.ImplicitBuiltinTypeRef, *hir.ImplicitNullableAnyTypeRef:
		return
	}
	// shouldSkipErrorTypeReporting: copies of type refs made by the raw builder are not checked
	// (the original is).
	if !tr.Source.IsReal() {
		return
	}
	ty := tr.Ty
	if ty == 0 {
		ty = headerType
	}
	node := &TypeRefNode{a, id, tr, ty, nested, expressionTypeArgument}
	c.runTypeRef(node)
	for _, x := range tr.Annotations {
		c.visitExpr(a, x)
	}
	for _, n := range nestedTypes(a, id, ty) {
		c.visitTypeRefIn(a, n.id, n.ty, true, false)
	}
}

// visitResolvedTypeRef visits a type ref resolution created outside of the arena (no id, no
// annotations, no nested type refs).
func (c *collector) visitResolvedTypeRef(a Arena, tr *hir.TypeRef) {
	node := &TypeRefNode{Arena: a, TypeRef: tr, Ty: tr.Ty}
	c.runTypeRef(node)
}

// ------------------------------------------------------------------------------ expressions

func (c *collector) checkExpression(e *ExprNode) {
	ec := &c.checkers.Expressions
	c.runExpr(ec.Basic, e)
	switch k := e.Expr.Kind.(type) {
	case *hir.QualifiedAccess:
		switch k.Callee.Kind {
		case hir.RefThis, hir.RefBoundThis, hir.RefImplicitThis:
			c.runExpr(ec.ThisReceiverExpression, e)
		}
		c.runExpr(ec.QualifiedAccessExpression, e)
		c.runExpr(ec.PropertyAccessExpression, e)
	case *hir.Call:
		c.runExpr(ec.QualifiedAccessExpression, e)
		c.runExpr(ec.Call, e)
		c.runExpr(ec.FunctionCall, e)
	case *hir.ComponentCall:
		c.runExpr(ec.QualifiedAccessExpression, e)
		c.runExpr(ec.Call, e)
		c.runExpr(ec.FunctionCall, e)
		c.runExpr(ec.ComponentCall, e)
	case *hir.IntegerLiteralOperatorCall:
		c.runExpr(ec.IntegerLiteralOperatorCall, e)
	case *hir.CallableReference:
		c.runExpr(ec.QualifiedAccessExpression, e)
		c.runExpr(ec.CallableReferenceAccess, e)
	case *hir.Assignment:
		c.runExpr(ec.VariableAssignment, e)
	case *hir.Try:
		c.runExpr(ec.TryExpression, e)
	case *hir.When:
		c.runExpr(ec.WhenExpression, e)
	case *hir.While, *hir.DoWhile:
		c.runExpr(ec.LoopExpression, e)
	case *hir.Break, *hir.Continue:
		c.runExpr(ec.LoopJump, e)
	case *hir.BooleanOperator:
		c.runExpr(ec.BooleanOperatorExpression, e)
	case *hir.Return:
		c.runExpr(ec.ReturnExpression, e)
	case *hir.Block:
		c.runExpr(ec.Block, e)
	case *hir.AnnotationCall:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.AnnotationCall, e)
	case *hir.CheckNotNull:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.CheckNotNullCall, e)
	case *hir.Elvis:
		c.runExpr(ec.ElvisExpression, e)
	case *hir.GetClass:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.GetClassCall, e)
	case *hir.SafeCall:
		c.runExpr(ec.SafeCallExpression, e)
	case *hir.SmartCast:
		c.runExpr(ec.SmartCastExpression, e)
	case *hir.TypeOperatorCall:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.TypeOperatorCall, e)
	case *hir.ResolvedQualifierExpr:
		c.runExpr(ec.ResolvedQualifier, e)
	case *hir.Equality:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.EqualityOperatorCall, e)
	case *hir.StringConcatenation:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.StringConcatenationCall, e)
	case *hir.Throw:
		c.runExpr(ec.ThrowExpression, e)
	case *hir.Literal:
		c.runExpr(ec.LiteralExpression, e)
	case *hir.AnonymousFunctionExpr:
		c.runExpr(ec.AnonymousFunctionAsExpression, e)
	case *hir.DelegatedConstructorCall:
		c.runExpr(ec.Call, e)
		c.runExpr(ec.DelegatedConstructorCall, e)
	case *hir.CollectionLiteral:
		c.runExpr(ec.CollectionLiteral, e)
	case *hir.InaccessibleReceiver:
		c.runExpr(ec.InaccessibleReceiver, e)
	}
}

func (c *collector) visitExpr(a Arena, id sema.ExprId) {
	isContractCall := c.hasContractCall && !a.IsFile() && c.contractCall == callOrAssignment{a.Body, id}
	if isContractCall {
		if c.ctx.IsContractBody {
			panic("checkers: nested contract body")
		}
		c.ctx.IsContractBody = true
	}
	c.ctx.containingExprs = append(c.ctx.containingExprs, id)
	c.visitExprInner(a, id)
	c.ctx.containingExprs = c.ctx.containingExprs[:len(c.ctx.containingExprs)-1]
	if isContractCall {
		c.ctx.IsContractBody = false
	}
}

// visitRoot visits the root of another arena (a body or annotation arguments): the enclosing
// expressions of the current arena are not its containing elements.
func (c *collector) visitRoot(a Arena, id sema.ExprId) {
	saved := c.ctx.containingExprs
	c.ctx.containingExprs = nil
	c.visitExpr(a, id)
	c.ctx.containingExprs = saved
}

func isCallOrAssignment(k hir.ExprKind) bool {
	switch k.(type) {
	case *hir.QualifiedAccess, *hir.Call, *hir.ComponentCall, *hir.AnnotationCall, *hir.Assignment, *hir.DelegatedConstructorCall, *hir.CallableReference:
		return true
	}
	return false
}

func (c *collector) visitExprInner(a Arena, id sema.ExprId) {
	node := c.exprNodes.New()
	*node = newExprNode(a, id)
	// Annotation call arguments live in their own arena (ArgumentsBody).
	if call, ok := node.Expr.Kind.(*hir.AnnotationCall); ok {
		c.checkExpression(node)
		savedInline := c.ctx.InlineFunction
		c.ctx.InlineFunction = 0
		c.ctx.callsOrAssignments = append(c.ctx.callsOrAssignments, callOrAssignment{a.Body, id})
		// annotationTypeRef (opt-in and deprecation of the annotation class).
		// The type of a type ref naming a type alias keeps the alias as its abbreviation.
		headerType := AnnotationClass(c.ctx, a, id)
		if a.IsFile() {
			if t, ok := c.ctx.R.AliasedAnnotationType(c.ctx.Session, c.ctx.FileIdx, id); ok {
				headerType = t
			}
		}
		c.visitTypeRef(a, call.TypeRef, headerType)
		var args Arena
		hasArgs := false
		if !a.IsFile() && a.Body == call.ArgumentsBody {
			args, hasArgs = a, true
		} else if b, _, ok := c.ctx.Bodies.Resolved(call.ArgumentsBody); ok {
			args, hasArgs = Arena{A: b, Body: call.ArgumentsBody}, true
		}
		if hasArgs {
			// A call of the file arena is resolved as a copy in the argument arena: its argument
			// mapping names the resolved arguments (a qualifier replaces the raw access).
			resolved := node.Expr
			if args.Body != a.Body {
				if x, ok := c.ctx.Bodies.AnnotationCall(call.ArgumentsBody); ok {
					resolved = args.Expr(x)
				}
			}
			for _, x := range annotationArguments(resolved) {
				if args.Body == a.Body {
					c.visitExpr(args, x)
				} else {
					c.visitRoot(args, x)
				}
			}
		}
		c.ctx.callsOrAssignments = c.ctx.callsOrAssignments[:len(c.ctx.callsOrAssignments)-1]
		c.ctx.InlineFunction = savedInline
		return
	}
	c.checkExpression(node)
	callOrAssign := isCallOrAssignment(node.Expr.Kind)
	if callOrAssign {
		c.ctx.callsOrAssignments = append(c.ctx.callsOrAssignments, callOrAssignment{a.Body, id})
	}
	for _, x := range a.ExprAnnotations(id) {
		c.visitExpr(a, x)
	}
	c.visitChildren(a, id)
	if callOrAssign {
		c.ctx.callsOrAssignments = c.ctx.callsOrAssignments[:len(c.ctx.callsOrAssignments)-1]
	}
}

// visitChildren is acceptChildren of an expression.
func (c *collector) visitChildren(a Arena, id sema.ExprId) {
	typeArgs := func(args []hir.TypeProjectionRef) {
		for _, x := range args {
			switch x.Kind {
			case hir.ProjInvariant, hir.ProjIn, hir.ProjOut:
				c.visitTypeRefIn(a, x.TypeRef, 0, false, true)
			}
		}
	}
	visit := func(x sema.ExprId) { c.visitExpr(a, x) }
	switch k := a.Expr(id).Kind.(type) {
	case *hir.Block:
		for _, s := range k.Statements {
			if s.IsDecl {
				c.visitDecl(a, s.Decl)
			} else {
				c.visitExpr(a, s.Expr)
			}
		}
	case *hir.AnonymousFunctionExpr:
		c.visitDecl(a, k.Decl)
	case *hir.AnonymousObjectExpr:
		c.visitDecl(a, k.Decl)
	case *hir.When:
		if k.SubjectVariable != 0 {
			c.visitDecl(a, k.SubjectVariable)
		}
		for _, br := range k.Branches {
			c.visitExpr(a, br.Condition)
			c.visitExpr(a, br.Result)
		}
	case *hir.Try:
		c.visitExpr(a, k.Block)
		for _, ct := range k.Catches {
			c.visitDecl(a, ct.Parameter)
			c.visitExpr(a, ct.Block)
		}
		if k.Finally != 0 {
			c.visitExpr(a, k.Finally)
		}
	case *hir.TypeOperatorCall:
		c.visitExpr(a, k.Argument)
		c.visitTypeRef(a, k.TypeRef, 0)
	case *hir.QualifiedAccess:
		forEachChild(k, visit)
		typeArgs(k.TypeArguments)
	case *hir.CallableReference:
		forEachChild(k, visit)
		typeArgs(k.TypeArguments)
	case *hir.Call:
		forEachChild(k, visit)
		typeArgs(k.TypeArguments)
	case *hir.ResolvedQualifierExpr:
		forEachChild(k, visit)
		typeArgs(k.Q.TypeArgumentRefs)
	case *hir.DelegatedConstructorCall:
		forEachChild(k, visit)
		// constructedTypeRef: the class's super type ref an implicit super call was given (an
		// explicit call's copy has the ImplicitTypeRef kind, which is not checked).
		if k.SuperType != 0 {
			c.visitSharedSuperTypeRef(int(k.SuperType - 1))
		}
	case *hir.ErrorExpr:
		forEachChild(k, visit)
		// FirErrorExpression.acceptChildren visits nonExpressionElement too (R23: the Rust ktrs
		// skips it, so `val a = m["k"] = v` misses NO_SET_METHOD).
		switch {
		case !k.HasNonExpression:
		case k.NonExpression.IsDecl:
			// A labeled declaration with forbidden labels (`a@ b@ fun f() {}`).
			c.visitDecl(a, k.NonExpression.Decl)
		default:
			c.visitExpr(a, k.NonExpression.Expr)
		}
	default:
		forEachChild(k, visit)
	}
}

// visitSharedSuperTypeRef visits again the super type ref of the innermost containing class at
// index (a FirResolvedTypeRef shared by another element of the tree: a delegate field's
// returnTypeRef, an implicit super call's constructedTypeRef).
func (c *collector) visitSharedSuperTypeRef(index int) {
	for i := len(c.ctx.ContainingDeclarations) - 1; i >= 0; i-- {
		d := c.ctx.ContainingDeclarations[i]
		k, ok := d.Decl.Kind.(*hir.ClassDecl)
		if !ok {
			continue
		}
		var ty sema.TypeId
		if d.Symbol.Kind == resolver.DeclClass {
			if s, ok := d.Symbol.Class.Data().Supertypes.Get(); ok && len(s) == len(k.SuperTypes) {
				ty = s[index]
			}
		}
		// The containing expressions are of another arena (the constructor's).
		savedExprs, savedCalls := c.ctx.containingExprs, c.ctx.callsOrAssignments
		c.ctx.containingExprs, c.ctx.callsOrAssignments = nil, nil
		c.visitTypeRef(d.Arena, k.SuperTypes[index], ty)
		c.ctx.containingExprs, c.ctx.callsOrAssignments = savedExprs, savedCalls
		return
	}
	panic("checkers: implicit super call outside of a class")
}

// forEachChild is the acceptChildren order of the checkers: body.ForEachChild with the resolved
// receivers of calls, the `do`-`while` block before its condition and no non-expression element
// of an error expression (visitExprInner visits it after the other children).
func forEachChild(kind hir.ExprKind, f func(sema.ExprId)) {
	switch k := kind.(type) {
	case *hir.Call:
		if k.ExplicitReceiver != 0 {
			f(k.ExplicitReceiver)
		}
		if a := k.Resolved; a != nil {
			for _, r := range []sema.ExprId{a.DispatchReceiver, a.ExtensionReceiver} {
				if r != 0 && r != k.ExplicitReceiver {
					f(r)
				}
			}
			for _, r := range a.ContextArguments {
				if r != k.ExplicitReceiver {
					f(r)
				}
			}
		}
		if a := k.Resolved; a != nil && a.HasArgumentMapping {
			for _, m := range a.ArgumentMapping {
				f(m.Expr)
			}
			// buildArgumentListForErrorCall: the argument list of an error call keeps the
			// arguments mapped to no parameter (too many, passed twice).
			if body.IsErrorReference(&k.Callee) {
				for _, x := range k.Arguments {
					if !slices.ContainsFunc(a.ArgumentMapping, func(m hir.MappedArgument) bool { return m.Expr == x.Expr }) {
						f(x.Expr)
					}
				}
			}
		} else {
			for _, x := range k.Arguments {
				f(x.Expr)
			}
		}
	case *hir.DoWhile:
		f(k.Block)
		f(k.Condition)
	case *hir.ErrorExpr:
		if k.Expression != 0 {
			f(k.Expression)
		}
	case *hir.AnnotationCall, *hir.DesugaredAssignmentValueReference:
	default:
		body.ForEachChild(kind, f)
	}
}

// annotationArguments are the argument expressions of an annotation call (resolved mapping or
// raw arguments).
func annotationArguments(call *hir.Expr) []sema.ExprId {
	k, ok := call.Kind.(*hir.AnnotationCall)
	if !ok {
		return nil
	}
	var out []sema.ExprId
	// argumentList: the resolved argument list when the arguments were mapped, else the
	// original one (e.g. an invisible annotation constructor).
	if k.Resolved != nil && (len(k.Resolved.ArgumentMapping) > 0 || len(k.Arguments) == 0) {
		for _, m := range k.Resolved.ArgumentMapping {
			out = append(out, m.Expr)
		}
		return out
	}
	for _, x := range k.Arguments {
		out = append(out, x.Expr)
	}
	return out
}

// AnnotationClass is the resolved annotation class type of an annotation call of arena.
func AnnotationClass(ctx *Context, a Arena, x sema.ExprId) sema.TypeId {
	call := a.Expr(x)
	if k, ok := call.Kind.(*hir.AnnotationCall); ok && k.Resolved != nil {
		return k.Resolved.Ty
	}
	if !a.IsFile() {
		// annotationTypeRef.coneType of an annotation without arguments to resolve.
		return call.Ty
	}
	class, ok := ctx.R.AnnotationClassOf(ctx.Session, ctx.FileIdx, x)
	if !ok {
		return 0
	}
	return sema.ClassType(class, nil, false)
}
