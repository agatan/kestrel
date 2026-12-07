// Package rawbuilder is the raw HIR builder: it converts the lossless CST of a Kotlin file into
// a hir.File. Port of crates/kestrel_hir_builder (itself a port of
// compiler/fir/raw-fir/psi2fir/.../PsiRawFirBuilder.kt and raw-fir.common's
// AbstractRawFirBuilder.kt, ConversionUtils.kt, Context.kt, Destructuring.kt from the Kotlin
// project, Apache License 2.0).
//
// Upstream function names are kept (camelCase) so that the code can be diffed against the
// Kotlin sources. As in the Rust port: nodes live in arenas and are patched in place by id;
// function and loop targets are bound when the target is created; every non-local executable
// body gets its own Body arena (withBody). Script, REPL snippet and code fragment conversion
// and the IDE lazy body mode are not ported.
package rawbuilder

import (
	"sync"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

// BuildFile builds the raw HIR of a parsed .kt file.
func BuildFile(t *syntax.Tree, fileId sema.FileId) *hir.File {
	return BuildFileWith(t, fileId, DefaultLanguageSettings())
}

// BuildFileWith builds the raw HIR with explicit language settings.
func BuildFileWith(t *syntax.Tree, fileId sema.FileId, settings LanguageSettings) *hir.File {
	b := newBuilder(t, settings)
	defer b.release()
	f := b.visitKtFile(fileId)
	separateKeptArenas(f)
	return f
}

// separateKeptArenas moves the arenas that stay for the whole analysis (the file's declarations
// and every body the release keeps: property initializers, accessors, defaults, annotation
// arguments, ...) out of the builder's slabs into their own allocations (Wave 3 A2). The slabs
// are shared by all the arenas of the file (payloads 256 at a time, expressions 4,096), so one
// kept arena would otherwise hold the chunks of the released function bodies around it.
func separateKeptArenas(f *hir.File) {
	releasable := map[sema.BodyId]bool{}
	for _, id := range f.ReleasableBodies() {
		releasable[id] = true
	}
	f.Arena = f.Arena.Clone()
	for i := range f.Bodies {
		if !releasable[sema.BodyIdOf(i)] {
			f.Bodies[i] = f.Bodies[i].Clone()
		}
	}
}

// LanguageSettings are the LanguageFeatures consulted by the raw builder.
type LanguageSettings struct {
	// ParseLambdaWithSuspendModifier (since 2.3): `suspend { }` is a suspend lambda.
	ParseLambdaWithSuspendModifier bool
	// ForbidParenthesizedLhsInAssignments (not enabled by default).
	ForbidParenthesizedLhsInAssignments bool
	// EnableNameBasedDestructuringShortForm (not enabled by default).
	EnableNameBasedDestructuringShortForm bool
}

// DefaultLanguageSettings are those of Kotlin 2.3.
func DefaultLanguageSettings() LanguageSettings {
	return LanguageSettings{ParseLambdaWithSuspendModifier: true}
}

// ---------------------------------------------------------------------------- arenas

// arenaKey is the arena a node lives in: the file (0) or a body.
type arenaKey = sema.BodyId

const fileArena arenaKey = 0

// declLoc is a declaration together with the arena it lives in.
type declLoc struct {
	key arenaKey
	id  sema.DeclId
}

// typeRefLoc is a type reference together with the arena it lives in.
type typeRefLoc struct {
	key arenaKey
	id  sema.TypeRefId
}

// fir is the result of converting a CST element (FirElement): an expression-like statement or
// a declaration.
type fir struct {
	isDecl bool
	expr   sema.ExprId
	decl   sema.DeclId
}

func firExpr(e sema.ExprId) fir { return fir{expr: e} }
func firDecl(d sema.DeclId) fir { return fir{isDecl: true, decl: d} }

func (f fir) stmt() hir.Stmt {
	if f.isDecl {
		return hir.DeclStmt(f.decl)
	}
	return hir.ExprStmt(f.expr)
}

// ---------------------------------------------------------------------------- context

// functionTarget is FirFunctionTarget.
type functionTarget struct {
	labelName sema.Name // 0: none
	isLambda  bool
	// isAnonymous: lambdas and anonymous functions (returns target AnonymousFunction).
	isAnonymous bool
	decl        declLoc
}

// loopTargetEntry is FirLoopTarget.
type loopTargetEntry struct {
	labelName sema.Name
	key       arenaKey
	loopExpr  sema.ExprId
}

type capturedTypeParameters struct {
	isInnerOrLocal bool
	params         []declLoc
}

// context is Context (raw-fir.common/.../Context.kt).
type context struct {
	packageFqName                 sema.FqName
	className                     sema.FqName
	inLocalContext                bool
	classNameBeforeLocalContext   sema.FqName
	firFunctionTargets            []functionTarget
	calleeNamesForLambda          []sema.Name // 0: none
	firLabels                     []hir.Label
	firLabelUserNode              syntax.NodeID
	hasFirLabelUserNode           bool
	firLoopTargets                []loopTargetEntry
	capturedTypeParameters        []capturedTypeParameters
	arraySetArgument              map[syntax.NodeID]sema.ExprId
	dispatchReceiverTypesStack    []sema.ClassId
	containerIsExpect             bool
	containerDepth                uint32
	currentCompanionBlockOwner    uint32
	hasCurrentCompanionBlockOwner bool
}

func newContext() context {
	return context{packageFqName: sema.FqRoot, className: sema.FqRoot, classNameBeforeLocalContext: sema.FqRoot,
		arraySetArgument: map[syntax.NodeID]sema.ExprId{}}
}

// currentClassId is currentClassId.
func (c *context) currentClassId(localPackage sema.FqName) sema.ClassId {
	if c.inLocalContext {
		return sema.NewClassId(localPackage, c.className, true)
	}
	return sema.NewClassId(c.packageFqName, c.className, false)
}

// getLastLabel is getLastLabel(currentNode).
func (c *context) getLastLabel(current syntax.NodeID) (hir.Label, bool) {
	if c.hasFirLabelUserNode && c.firLabelUserNode == current && len(c.firLabels) > 0 {
		return c.firLabels[len(c.firLabels)-1], true
	}
	return hir.Label{}, false
}

// forwardLabelUsagePermission is forwardLabelUsagePermission.
func (c *context) forwardLabelUsagePermission(currentUser syntax.NodeID, newUser syntax.NodeID, hasNew bool) {
	if c.hasFirLabelUserNode && c.firLabelUserNode == currentUser {
		c.firLabelUserNode, c.hasFirLabelUserNode = newUser, hasNew
	}
}

// builtins are the class ids of the builtin types the raw builder references.
type builtins struct {
	any, unit, nothing, enum, annotation, richError, array, string, enumEntries sema.ClassId
	// localPackage is CallableId.PACKAGE_FQ_NAME_FOR_LOCAL (`<local>`).
	localPackage sema.FqName
}

var theBuiltins = newBuiltins()

func newBuiltins() builtins {
	return builtins{
		any: sema.ParseClassId("kotlin/Any"), unit: sema.ParseClassId("kotlin/Unit"), nothing: sema.ParseClassId("kotlin/Nothing"),
		enum: sema.ParseClassId("kotlin/Enum"), annotation: sema.ParseClassId("kotlin/Annotation"), richError: sema.ParseClassId("kotlin/Error"),
		array: sema.ParseClassId("kotlin/Array"), string: sema.ParseClassId("kotlin/String"), enumEntries: sema.ParseClassId("kotlin/enums/EnumEntries"),
		localPackage: sema.FqRoot.Child(nLocal),
	}
}

// Names used by the raw builder (SpecialNames, OperatorNameConventions, ...).
var (
	nNoNameProvided         = sema.NewName("<no name provided>")
	nAnonymous              = sema.NewName("<anonymous>")
	nInit                   = sema.NewName("<init>")
	nUnary                  = sema.NewName("<unary>")
	nWhenSubject            = sema.NewName("<when-subject>")
	nIteratorVar            = sema.NewName("<iterator>")
	nDestruct               = sema.NewName("<destruct>")
	nLocal                  = sema.NewName("<local>")
	nUnderscoreForUnusedVar = sema.NewName("<unused var>")
	nImplicitSetParameter   = sema.NewName("<set-?>")
	nArray                  = sema.NewName("<array>")
	nNoAnnotationName       = sema.NewName("<no-annotation-name>")
	nBackingField           = sema.NewName("field")
	nDefaultValueParameter  = sema.NewName("value")
	nInvoke                 = sema.NewName("invoke")
	nIterator               = sema.NewName("iterator")
	nNext                   = sema.NewName("next")
	nHasNext                = sema.NewName("hasNext")
	nGet                    = sema.NewName("get")
	nSet                    = sema.NewName("set")
	nContains               = sema.NewName("contains")
	nCompareTo              = sema.NewName("compareTo")
	nNot                    = sema.NewName("not")
	nInc                    = sema.NewName("inc")
	nDec                    = sema.NewName("dec")
	nUnaryPlus              = sema.NewName("unaryPlus")
	nUnaryMinus             = sema.NewName("unaryMinus")
	nPlus                   = sema.NewName("plus")
	nMinus                  = sema.NewName("minus")
	nTimes                  = sema.NewName("times")
	nDiv                    = sema.NewName("div")
	nRem                    = sema.NewName("rem")
	nRangeTo                = sema.NewName("rangeTo")
	nRangeUntil             = sema.NewName("rangeUntil")
	nPlusAssign             = sema.NewName("plusAssign")
	nMinusAssign            = sema.NewName("minusAssign")
	nTimesAssign            = sema.NewName("timesAssign")
	nDivAssign              = sema.NewName("divAssign")
	nRemAssign              = sema.NewName("remAssign")
	nGetValue               = sema.NewName("getValue")
	nSetValue               = sema.NewName("setValue")
	nProvideDelegate        = sema.NewName("provideDelegate")
	nValues                 = sema.NewName("values")
	nValueOf                = sema.NewName("valueOf")
	nEntries                = sema.NewName("entries")
	nCopy                   = sema.NewName("copy")
)

// ---------------------------------------------------------------------------- builder

type savedArena struct {
	key   arenaKey
	arena hir.Body
}

type builder struct {
	t *syntax.Tree
	// scratch is the reused arena bodies are built in (bodies do not nest); a finished body
	// is copied out at its exact size into the slabs.
	scratch  hir.Body
	exprSlab []hir.Expr
	declSlab []hir.Decl
	typeSlab []hir.TypeRef
	// arena is the arena nodes are currently allocated in.
	arena hir.Body
	key   arenaKey
	// saved are the outer arenas while building a body (the file arena first).
	saved    []savedArena
	bodies   []hir.Body
	ctx      context
	builtins builtins
	slabs    slabs
	settings LanguageSettings
	// notConcat are the `+` expressions known not to flatten into a string concatenation
	// (see visitBinaryExpression); nil until the first failed attempt.
	notConcat map[syntax.NodeID]struct{}
}

// scratchPool recycles the scratch arenas of finished builders.
var scratchPool = sync.Pool{New: func() any { return new(hir.Body) }}

func newBuilder(t *syntax.Tree, settings LanguageSettings) *builder {
	b := &builder{t: t, key: fileArena, ctx: newContext(), builtins: theBuiltins, settings: settings}
	b.scratch = *scratchPool.Get().(*hir.Body)
	return b
}

// release returns the scratch arena to the pool.
func (b *builder) release() {
	s := b.scratch
	b.scratch = hir.Body{}
	scratchPool.Put(&s)
}

// withBody builds a non-local executable body in its own arena; nested bodies share the arena
// of the enclosing body.
func (b *builder) withBody(f func() sema.ExprId) hir.Code {
	var root sema.ExprId
	id := b.withBodyArena(func() { root = f() })
	return hir.Code{Body: id, Root: root}
}

// withBodyArena runs f in a body arena (the current one when already inside a body).
func (b *builder) withBodyArena(f func()) sema.BodyId {
	if b.key != fileArena {
		f()
		return b.key
	}
	id := sema.BodyIdOf(len(b.bodies))
	b.bodies = append(b.bodies, hir.Body{})
	b.saved = append(b.saved, savedArena{b.key, b.arena})
	b.arena = hir.Body{Exprs: b.scratch.Exprs[:0], Decls: b.scratch.Decls[:0], TypeRefs: b.scratch.TypeRefs[:0]}
	b.key = id
	f()
	outer := b.saved[len(b.saved)-1]
	b.saved = b.saved[:len(b.saved)-1]
	b.scratch.Exprs, b.scratch.Decls, b.scratch.TypeRefs = b.arena.Exprs, b.arena.Decls, b.arena.TypeRefs
	b.bodies[id.Idx()] = hir.Body{
		Exprs:           carve(&b.exprSlab, b.arena.Exprs),
		Decls:           carve(&b.declSlab, b.arena.Decls),
		TypeRefs:        carve(&b.typeSlab, b.arena.TypeRefs),
		ExprAnnotations: b.arena.ExprAnnotations,
	}
	clear(b.scratch.Exprs)
	clear(b.scratch.Decls)
	clear(b.scratch.TypeRefs)
	b.arena, b.key = outer.arena, outer.key
	return id
}

// carve copies xs into the slab (a new chunk, twice the previous one up to 4096 elements,
// when the current one is full) and returns the copy, capped at its length: the finished
// bodies of a file share a few allocations.
func carve[T any](slab *[]T, xs []T) []T {
	if len(xs) == 0 {
		return nil
	}
	if cap(*slab)-len(*slab) < len(xs) {
		*slab = make([]T, 0, max(len(xs), min(4096, max(16, 2*cap(*slab)))))
	}
	start := len(*slab)
	*slab = append(*slab, xs...)
	return (*slab)[start:len(*slab):len(*slab)]
}

func (b *builder) arenaOf(key arenaKey) *hir.Body {
	if key == b.key {
		return &b.arena
	}
	for i := len(b.saved) - 1; i >= 0; i-- {
		if b.saved[i].key == key {
			return &b.saved[i].arena
		}
	}
	if key == fileArena {
		panic("rawbuilder: the file arena is always current or saved")
	}
	return &b.bodies[key.Idx()]
}

func (b *builder) loc(id sema.DeclId) declLoc           { return declLoc{b.key, id} }
func (b *builder) typeLoc(id sema.TypeRefId) typeRefLoc { return typeRefLoc{b.key, id} }

// declRef is the reference from the current arena to loc.
func (b *builder) declRef(l declLoc) hir.DeclRef {
	if l.key == b.key {
		return hir.LocalRef(l.id)
	}
	return hir.FileRef(l.id)
}

func (b *builder) expr(source hir.Source, kind hir.ExprKind) sema.ExprId {
	b.arena.Exprs = append(b.arena.Exprs, hir.Expr{Source: source, Kind: kind})
	return sema.ExprIdOf(len(b.arena.Exprs) - 1)
}

func (b *builder) reserveExpr() sema.ExprId { return b.expr(sema.SourceNone, &hir.Stub{}) }

func (b *builder) e(id sema.ExprId) *hir.Expr { return &b.arena.Exprs[id.Idx()] }

// eAnnotations are the annotations of expression id of the current arena.
func (b *builder) eAnnotations(id sema.ExprId) []sema.ExprId { return b.arena.ExprAnnotations[id] }

// addEAnnotations appends annotations to expression id of the current arena.
func (b *builder) addEAnnotations(id sema.ExprId, annotations []sema.ExprId) {
	if len(annotations) == 0 {
		return
	}
	if b.arena.ExprAnnotations == nil {
		b.arena.ExprAnnotations = map[sema.ExprId][]sema.ExprId{}
	}
	b.arena.ExprAnnotations[id] = append(b.arena.ExprAnnotations[id], annotations...)
}

// setEAnnotations replaces the annotations of expression id of the current arena.
func (b *builder) setEAnnotations(id sema.ExprId, annotations []sema.ExprId) {
	delete(b.arena.ExprAnnotations, id)
	b.addEAnnotations(id, annotations)
}

func (b *builder) decl(d hir.Decl) sema.DeclId {
	b.arena.Decls = append(b.arena.Decls, d)
	return sema.DeclIdOf(len(b.arena.Decls) - 1)
}

// reservedKind is the kind of a reserved declaration until it is set (never mutated).
var reservedKind = &hir.DanglingModifierListDecl{}

// reserveDecl reserves a declaration id (filled with setDecl).
func (b *builder) reserveDecl() sema.DeclId {
	return b.decl(hir.Decl{Source: sema.SourceNone, Name: nNoNameProvided, Kind: reservedKind})
}

func (b *builder) setDecl(id sema.DeclId, d hir.Decl) { b.arena.Decls[id.Idx()] = d }
func (b *builder) d(id sema.DeclId) *hir.Decl         { return &b.arena.Decls[id.Idx()] }

func (b *builder) typeRef(source hir.Source, kind hir.TypeRefKind) sema.TypeRefId {
	b.arena.TypeRefs = append(b.arena.TypeRefs, hir.TypeRef{Source: source, Kind: kind})
	return sema.TypeRefIdOf(len(b.arena.TypeRefs) - 1)
}

func (b *builder) tr(id sema.TypeRefId) *hir.TypeRef { return &b.arena.TypeRefs[id.Idx()] }

// implicitType is FirImplicitTypeRefImplWithoutSource.
func (b *builder) implicitType() sema.TypeRefId {
	return b.typeRef(sema.SourceNone, &hir.ImplicitTypeRef{})
}

func (b *builder) implicitBuiltin(class sema.ClassId) sema.TypeRefId {
	return b.typeRef(sema.SourceNone, alloc(&b.slabs.ImplicitBuiltinTypeRef, hir.ImplicitBuiltinTypeRef{Class: class}))
}

func (b *builder) implicitUnitType() sema.TypeRefId { return b.implicitBuiltin(b.builtins.unit) }
func (b *builder) implicitAnyType() sema.TypeRefId  { return b.implicitBuiltin(b.builtins.any) }

// copyTypeRef is copyWithNewSourceKind(kind): a copy of the type reference in the current
// arena (hasKind false: no new kind). Within the same arena the copy shares the child nodes;
// across arenas it is a deep copy (syntactic type references are converted again from the
// CST).
func (b *builder) copyTypeRef(from typeRefLoc, kind sema.Desugaring, hasKind bool) sema.TypeRefId {
	tr := b.arenaOf(from.key).TypeRefs[from.id.Idx()]
	if from.key != b.key {
		tr = b.deepCopyTypeRef(from.key, tr)
	}
	if hasKind && !tr.Source.Src.IsNone() {
		tr.Source = tr.Source.WithKind(kind)
	}
	b.arena.TypeRefs = append(b.arena.TypeRefs, tr)
	return sema.TypeRefIdOf(len(b.arena.TypeRefs) - 1)
}

func (b *builder) deepCopyTypeRef(fromKey arenaKey, tr hir.TypeRef) hir.TypeRef {
	var kind hir.TypeRefKind
	switch k := tr.Kind.(type) {
	case *hir.GeneratedTypeRef:
		args := make([]sema.TypeRefId, len(k.Args))
		for i, a := range k.Args {
			args[i] = b.copyTypeRef(typeRefLoc{fromKey, a}, 0, false)
		}
		kind = alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: k.Class, Args: args})
	case *hir.TypeParameterTypeRef:
		l := declLoc{fromKey, k.Param.Id}
		if k.Param.IsFile {
			l = declLoc{fileArena, k.Param.Id}
		}
		kind = alloc(&b.slabs.TypeParameterTypeRef, hir.TypeParameterTypeRef{Param: b.declRef(l)})
	case *hir.ImplicitTypeRef, *hir.ImplicitBuiltinTypeRef, *hir.ResolvedTypeRef:
		kind = k
	default:
		// Syntactic type reference: convert the CST node again.
		if tr.Source.IsReal() && !tr.Source.Src.IsNone() {
			if r, ok := ast.AsKtTypeReference(b.t, syntax.NodeID(tr.Source.Src)); ok {
				id := b.toFirType(r)
				return b.arena.TypeRefs[id.Idx()]
			}
		}
		if e, ok := k.(*hir.ErrorTypeRef); ok {
			kind = &hir.ErrorTypeRef{Diagnostic: e.Diagnostic}
		} else {
			kind = &hir.ErrorTypeRef{Diagnostic: hir.SyntaxDiagnostic("Conversion failed")}
		}
	}
	return hir.TypeRef{Source: tr.Source, Kind: kind}
}

// ---------------------------------------------------------------------------- sources

func (b *builder) src(n syntax.NodeID) hir.Source { return sema.RealSource(sema.Src(n)) }

func (b *builder) fake(n syntax.NodeID, kind sema.Desugaring) hir.Source {
	return sema.FakeSource(sema.Src(n), kind)
}

func (b *builder) text(n syntax.NodeID) string      { return b.t.Str(n) }
func (b *builder) kind(n syntax.NodeID) syntax.Kind { return b.t.Kind(n) }

func (b *builder) errorExpr(source hir.Source, d hir.Diagnostic) sema.ExprId {
	return b.expr(source, &hir.ErrorExpr{Diagnostic: d})
}

// ---------------------------------------------------------------------------- context helpers

// withContainer is withContainerSymbol (only the stack depth matters here).
func (b *builder) withContainer(isLocal bool, f func()) {
	if !isLocal {
		b.ctx.containerDepth++
	}
	f()
	if !isLocal {
		b.ctx.containerDepth--
	}
}

// isDirectlyInsideCompanionBlock is isDirectlyInsideCompanionBlock.
func (b *builder) isDirectlyInsideCompanionBlock() bool {
	return b.ctx.hasCurrentCompanionBlockOwner && b.ctx.currentCompanionBlockOwner == b.ctx.containerDepth
}

// withForcedLocalContext is withForcedLocalContext.
func (b *builder) withForcedLocalContext(f func()) {
	oldLocal := b.ctx.inLocalContext
	b.ctx.inLocalContext = true
	oldBefore := b.ctx.classNameBeforeLocalContext
	if !oldLocal {
		b.ctx.classNameBeforeLocalContext = b.ctx.className
	}
	oldClassName := b.ctx.className
	b.ctx.className = sema.FqRoot
	f()
	b.ctx.classNameBeforeLocalContext = oldBefore
	b.ctx.inLocalContext = oldLocal
	b.ctx.className = oldClassName
}

// withChildClassName is withChildClassName.
func (b *builder) withChildClassName(name sema.Name, isExpect, forceLocalContext bool, f func()) {
	if forceLocalContext {
		b.withForcedLocalContext(func() { b.withChildClassNameRegardlessLocalContext(name, isExpect, f) })
	} else {
		b.withChildClassNameRegardlessLocalContext(name, isExpect, f)
	}
}

func (b *builder) withChildClassNameRegardlessLocalContext(name sema.Name, isExpect bool, f func()) {
	oldClassName := b.ctx.className
	b.ctx.className = oldClassName.Child(name)
	previousIsExpect := b.ctx.containerIsExpect
	b.ctx.containerIsExpect = previousIsExpect || isExpect
	dispatchReceivers := len(b.ctx.dispatchReceiverTypesStack)
	f()
	b.ctx.dispatchReceiverTypesStack = b.ctx.dispatchReceiverTypesStack[:dispatchReceivers]
	b.ctx.className = oldClassName
	b.ctx.containerIsExpect = previousIsExpect
}

// withCapturedTypeParameters is withCapturedTypeParameters.
func (b *builder) withCapturedTypeParameters(status bool, params []sema.DeclId, f func()) {
	locs := make([]declLoc, len(params))
	for i, p := range params {
		locs[i] = b.loc(p)
	}
	b.ctx.capturedTypeParameters = append(b.ctx.capturedTypeParameters, capturedTypeParameters{status, locs})
	f()
	b.ctx.capturedTypeParameters = b.ctx.capturedTypeParameters[:len(b.ctx.capturedTypeParameters)-1]
}

// appendOuterTypeParameters is appendOuterTypeParameters.
func (b *builder) appendOuterTypeParameters(ignoreLastLevel bool) []hir.DeclRef {
	var out []hir.DeclRef
	captured := b.ctx.capturedTypeParameters
	for index := len(captured) - 1; index >= 0; index-- {
		if index+1 < len(captured) || !ignoreLastLevel {
			for _, p := range captured[index].params {
				out = append(out, b.declRef(p))
			}
		}
		if !captured[index].isInnerOrLocal {
			break
		}
	}
	return out
}

// withNewLabel is withNewLabel.
func (b *builder) withNewLabel(label hir.Label, userNode syntax.NodeID, hasUser bool, f func()) {
	b.ctx.firLabels = append(b.ctx.firLabels, label)
	b.ctx.firLabelUserNode, b.ctx.hasFirLabelUserNode = userNode, hasUser
	f()
	b.ctx.firLabels = b.ctx.firLabels[:len(b.ctx.firLabels)-1]
	b.ctx.hasFirLabelUserNode = false
}

// currentDispatchReceiverType is currentDispatchReceiverType() (ok false: none).
func (b *builder) currentDispatchReceiverType() (sema.ClassId, bool) {
	s := b.ctx.dispatchReceiverTypesStack
	if len(s) == 0 {
		return 0, false
	}
	return s[len(s)-1], true
}

func (b *builder) currentClassId() sema.ClassId { return b.ctx.currentClassId(b.builtins.localPackage) }
