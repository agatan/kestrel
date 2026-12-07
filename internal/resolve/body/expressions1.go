package body

// Port of FirExpressionsResolveTransformer.kt and typeFromCallee/typeFromSymbol of ResolveUtils.kt
// from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
// contributors, Apache License 2.0). Modified: translated to Go.
//
// Not ported: context-sensitive resolution and its IDE hints, assign alterer and call refinement
// extensions (compiler plugins), REPL nodes, array literal resolution of the
// pre-collection-literals language versions inside annotations, lookup tracking.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// CallResolutionMode is CallResolutionMode.
type CallResolutionMode uint8

const (
	CallRegular CallResolutionMode = iota
	// CallProvideDelegate: the explicit receiver of provideDelegate is already resolved.
	CallProvideDelegate
	// CallOptionForAugmentedAssignment: resolution of one option of an augmented assignment: no
	// receiver/argument transformation, no completion.
	CallOptionForAugmentedAssignment
)

func errorTypeOf(text string) sema.TypeId {
	return sema.ErrorType(sema.ErrorKind{Tag: sema.ErrOther, Text: text})
}

// LiteralKindType is ConstantValueKind.expectedConeType.
func (b *Transformer) LiteralKindType(kind hir.LiteralKind) sema.TypeId {
	t := b.Builtin()
	switch kind {
	case hir.LitNull:
		return t.NullableNothing
	case hir.LitBoolean:
		return t.Boolean
	case hir.LitChar:
		return t.Char
	case hir.LitByte:
		return t.Byte
	case hir.LitShort:
		return t.Short
	case hir.LitInt, hir.LitIntegerLiteral:
		return t.Int
	case hir.LitLong:
		return t.Long
	case hir.LitUnsignedByte:
		return t.UByte
	case hir.LitUnsignedShort:
		return t.UShort
	case hir.LitUnsignedInt, hir.LitUnsignedIntegerLiteral:
		return t.UInt
	case hir.LitUnsignedLong:
		return t.ULong
	case hir.LitFloat:
		return t.Float
	case hir.LitDouble:
		return t.Double
	case hir.LitString:
		return t.String
	}
	return errorTypeOf("error literal")
}

// transformLiteralExpression is transformLiteralExpression.
func (b *Transformer) transformLiteralExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.Literal)
	kind, value := k.Kind, k.Value
	var ty sema.TypeId
	if kind == hir.LitIntegerLiteral || kind == hir.LitUnsignedIntegerLiteral {
		if value.Kind != hir.ValInteger {
			panic("body: integer literal without an integer value")
		}
		isUnsigned := kind == hir.LitUnsignedIntegerLiteral
		expressionType := ts.CreateIntegerLiteralConstant(value.I, isUnsigned, func(t sema.TypeId) bool {
			c := t.ClassId()
			if c == 0 {
				return false
			}
			_, ok := b.R.ClassLike(b.Session, c)
			return ok
		})
		switch {
		case expressionType.Kind() == sema.KError:
			ty = expressionType
		case expressionType.Kind() == sema.KClass:
			b.replaceLiteralKind(id, expressionType)
			ty = expressionType
		case mode.Kind == calls.ModeReceiverResolution && !mode.ForCallableReference:
			ty = ts.CreateIntegerLiteralOperator(isUnsigned, false)
		case mode.Kind == calls.ModeWithExpected || mode.Kind == calls.ModeContextIndependent || mode.Kind == calls.ModeAssignmentLValue || mode.Kind == calls.ModeReceiverResolution:
			expected := mode.ExpectedType()
			if expected != 0 {
				expected = b.FullyExpandedType(expected)
			}
			ty = ts.GetApproximatedIntegerLiteralType(expressionType, expected)
			b.replaceLiteralKind(id, ty)
		default:
			ty = expressionType
		}
	} else {
		ty = b.LiteralKindType(kind)
	}
	b.DFA.ExitLiteralExpression(b.DfaHost(), b.Xref(id))
	b.SetTy(id, ty)
	if ty.IsError() {
		// buildErrorExpression { expression = literalExpression; diagnostic = ... }: the
		// diagnostic of an integer literal out of range is reported by the raw builder; of the
		// integer literal types only "Unsigned integers need stdlib" is an error.
		dk := hir.DiagOther
		if kind == hir.LitUnsignedIntegerLiteral {
			dk = hir.DiagUnsignedNumbersAreNotPresent
		}
		return b.Alloc(b.E(id).Source, &hir.ErrorExpr{Diagnostic: hir.NewDiagnostic(dk, "literal type"), Expression: id}, ty)
	}
	return id
}

func (b *Transformer) replaceLiteralKind(id sema.ExprId, t sema.TypeId) {
	ids := sema.StandardClassIDs()
	c := t.ClassId()
	if c == 0 {
		return
	}
	var k hir.LiteralKind
	switch c {
	case ids.Int:
		k = hir.LitInt
	case ids.Long:
		k = hir.LitLong
	case ids.Byte:
		k = hir.LitByte
	case ids.Short:
		k = hir.LitShort
	case ids.UInt:
		k = hir.LitUnsignedInt
	case ids.ULong:
		k = hir.LitUnsignedLong
	case ids.UByte:
		k = hir.LitUnsignedByte
	case ids.UShort:
		k = hir.LitUnsignedShort
	default:
		return
	}
	b.Kind(id).(*hir.Literal).Kind = k
}

// transformStringConcatenationCall is transformStringConcatenationCall.
func (b *Transformer) transformStringConcatenationCall(id sema.ExprId, _ calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	b.DFA.EnterStringConcatenationCall()
	args := b.Kind(id).(*hir.StringConcatenation).Arguments
	out := make([]sema.ExprId, len(args))
	for i, a := range args {
		out[i] = b.TransformExpr(a, calls.ContextIndependent)
	}
	b.Kind(id).(*hir.StringConcatenation).Arguments = out
	b.SetTy(id, b.Builtin().String)
	b.DFA.ExitStringConcatenationCall(b.DfaHost(), b.Xref(id))
	return id
}

// transformQualifiedAccessExpression is transformQualifiedAccessExpression(qualifiedAccessExpression, data).
func (b *Transformer) transformQualifiedAccessExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	return b.transformQualifiedAccessExpressionImpl(id, mode, false, false)
}

// transformQualifiedAccessExpressionImpl is transformQualifiedAccessExpression(..., isUsedAsReceiver,
// isUsedAsGetClassReceiver, ...).
func (b *Transformer) transformQualifiedAccessExpressionImpl(id sema.ExprId, mode calls.Mode, isUsedAsReceiver, isUsedAsGetClassReceiver bool) sema.ExprId {
	qa, ok := b.Kind(id).(*hir.QualifiedAccess)
	if !ok {
		return b.TransformExpr(id, mode)
	}
	callee := qa.Callee
	if b.hasResolvedType(id) && callee.Kind != hir.RefNamed {
		return id
	}
	b.TransformAnnotationsOf(id)
	result := id
	switch callee.Kind {
	case hir.RefThis:
		result = b.transformThisReference(id, callee.Label, callee.Source, mode)
	case hir.RefImplicitThis:
		var bound hir.ThisOwner
		var ty sema.TypeId
		target := callee.ImplicitThis
		if !target.IsClass {
			s := b.DeclRefSymbol(target.Property)
			if s.Kind != LocalCallable {
				panic("body: implicit this bound to a non-callable")
			}
			ty = errorTypeOf("no receiver")
			if sig := SignatureOf(s.Callable); sig != nil && sig.Receiver != 0 {
				ty = sig.Receiver
			}
			bound = hir.ThisOwner{Kind: hir.ThisExtensionReceiver, Callable: s.Callable}
		} else if sym, ok := b.R.ClassLike(b.Session, target.Class); ok {
			bound, ty = hir.ThisOwner{Kind: hir.ThisClass, Class: sym}, memberscope.DefaultType(sym)
		} else {
			n := len(b.Ctx.ContainingClassDeclarations)
			if n == 0 {
				panic("body: implicit this outside a class")
			}
			bound = hir.ThisOwner{Kind: hir.ThisClass, Class: b.Ctx.ContainingClassDeclarations[n-1]}
			ty = sema.ErrorType(sema.ErrorKind{Tag: sema.ErrUnresolvedType, Text: target.Class.String()})
		}
		b.SetCallee(id, hir.Reference{Kind: hir.RefBoundThis, BoundThis: &hir.BoundThis{HasBound: true, Bound: bound, IsImplicit: true, Source: sema.SourceNone}, Source: sema.SourceNone})
		b.SetTy(id, ty)
	case hir.RefSuper:
		// A super that is not the receiver of a call (handled in transformExplicitReceiverOf).
		var containingCall sema.ExprId
		if sc := b.ContainingSafeCallExpression; sc != 0 {
			if k, ok := b.Kind(sc).(*hir.SafeCall); ok && k.Receiver == id {
				containingCall = k.Selector
			}
		}
		result = b.transformSuperReceiver(id, containingCall)
	case hir.RefDelegateField:
		b.SetTy(id, b.DelegateExpressionType(callee.Target))
	case hir.RefResolved:
		s := b.DeclRefSymbol(callee.Target)
		var symbol hir.ResolvedSymbol
		switch s.Kind {
		case LocalCallable:
			symbol = callableSym(s.Callable)
		case LocalClass:
			symbol = classSym(s.Class)
		case LocalTypeParameter:
			symbol = hir.ResolvedSymbol{Kind: hir.SymTypeParameter, TypeParam: s.TypeParam}
		default:
			panic("body: reference to " + callee.Name.String() + " before its declaration was resolved")
		}
		b.SetCallee(id, resolvedNamedRef(callee.Name, symbol, hir.ResolvedReferenceKind{}, callee.Source))
		b.storeTypeFromCallee(id, false)
	case hir.RefToSymbol:
		b.SetTy(id, errorTypeOf("symbol reference"))
	case hir.RefResolvedNamed, hir.RefResolvedError, hir.RefConeError, hir.RefError:
		if !b.hasResolvedType(id) {
			b.storeTypeFromCallee(id, false)
		}
	case hir.RefBoundThis, hir.RefWithCandidate:
	case hir.RefNamed:
		b.transformTypeArgumentsOf(id)
		transformed := b.ResolveVariableAccessAndSelectCandidate(id, isUsedAsReceiver, isUsedAsGetClassReceiver, mode)
		// buildResolvedQualifierForClass(..., annotations = qualifiedAccess.annotations).
		if transformed != id {
			if _, ok := b.Kind(transformed).(*hir.ResolvedQualifierExpr); ok {
				if a, ok := b.Arena.ExprAnnotations[id]; ok {
					if b.Arena.ExprAnnotations == nil {
						b.Arena.ExprAnnotations = map[sema.ExprId][]sema.ExprId{}
					}
					b.Arena.ExprAnnotations[transformed] = a
				}
			}
		}
		result = transformed
		if b.HasCandidate(transformed) {
			result = b.CompleteCall(transformed, mode, false)
		}
	}
	b.cfaAccessInDoWhileCondition(result)
	return b.addSmartcastIfNeeded(result, mode)
}

// transformThisReference is the FirThisReference branch of transformQualifiedAccessExpression.
func (b *Transformer) transformThisReference(id sema.ExprId, label sema.Name, source sema.Source, mode calls.Mode) sema.ExprId {
	allMatching := b.Ctx.TowerDataContext().Values.Get(label)
	var diagnostic *ConeDiagnostic
	var implicitReceiver *towerdata.ImplicitValue
	switch {
	case len(allMatching) == 1:
		implicitReceiver = allMatching[0]
	case len(allMatching) > 1:
		labelText := "null"
		if label != 0 {
			labelText = label.String()
		}
		anonymous := 0
		for _, v := range allMatching {
			if o := v.Bound.ContainingDeclarationIfParameter(); o.Callable != 0 && o.Callable.Kind() == sema.CallableAnonymousFunction {
				anonymous++
			}
		}
		var d ConeDiagnostic
		if anonymous >= len(allMatching)-1 {
			d = simpleCone("Clashing this@"+labelText, DkLabelNameClash)
		} else {
			d = simpleCone("Ambiguous this@"+labelText, DkAmbiguousLabel)
		}
		t := b.ErrorType(&d)
		if d.Simple == DkAmbiguousLabel {
			diag := b.Cone(d)
			b.SetCallee(id, hir.Reference{Kind: hir.RefBoundThis, Source: source, BoundThis: &hir.BoundThis{Label: label, Diagnostic: diag, Source: source}})
			b.SetTy(id, t)
			return id
		}
		diagnostic = &d
		implicitReceiver = allMatching[len(allMatching)-1]
	}
	var resultType sema.TypeId
	switch {
	case implicitReceiver != nil && implicitReceiver.Kind == towerdata.Inaccessible:
		var d ConeDiagnostic
		if implicitReceiver.InaccessibleKind == hir.InaccessibleOuterClassOfNonInner {
			d = ConeDiagnostic{Kind: ConeInaccessibleOuterClass, ClassSym: implicitReceiver.Bound.Class}
		} else {
			d = ConeDiagnostic{Kind: ConeInstanceAccessBeforeSuperCall, Reason: "<this>"}
		}
		resultType = b.ErrorType(&d)
		diagnostic = &d
	case implicitReceiver != nil:
		resultType = implicitReceiver.OriginalType()
		// (resultType as? ConeErrorType)?.diagnostic: e.g. the receiver of a lambda whose type
		// could not be inferred (ConeCannotInferValueParameterType).
		if d, ok := coneOfErrorType(resultType); ok {
			diagnostic = &d
		}
	default:
		var d ConeDiagnostic
		if label != 0 {
			d = simpleCone("Unresolved this@"+label.String(), DkUnresolvedLabel)
		} else {
			d = simpleCone("'this' is not defined in this context", DkNoThis)
		}
		resultType = b.ErrorType(&d)
		diagnostic = &d
	}
	bt := &hir.BoundThis{Label: label, Source: source}
	if implicitReceiver != nil {
		bt.HasBound, bt.Bound = true, thisOwner(implicitReceiver.Bound)
	}
	if diagnostic != nil {
		bt.Diagnostic = b.Cone(*diagnostic)
	}
	b.SetCallee(id, hir.Reference{Kind: hir.RefBoundThis, Source: source, BoundThis: bt})
	// buildList { val myList: MutableList<String> = this }: the constraint
	// MutableList<Ev> <: MutableList<String> for the lambda's inference session.
	if expected := mode.ExpectedType(); expected != 0 && b.InferenceSession != nil && b.InferenceSession.PCLA != nil {
		b.InferenceSession.PCLA.AddSubtypeConstraintIfCompatible(resultType, expected)
	}
	b.SetTy(id, resultType)
	return id
}

// thisOwner is the ThisOwner of an implicit value's bound symbol.
func thisOwner(s towerdata.BoundSymbol) hir.ThisOwner {
	switch s.Kind {
	case towerdata.BoundClass:
		return hir.ThisOwner{Kind: hir.ThisClass, Class: s.Class}
	case towerdata.BoundExtensionReceiver:
		return hir.ThisOwner{Kind: hir.ThisExtensionReceiver, Callable: s.Owner}
	}
	return hir.ThisOwner{Kind: hir.ThisContextReceiver, Callable: s.Parameter}
}

// transformSuperReceiver is transformSuperReceiver (containingCall 0: none).
func (b *Transformer) transformSuperReceiver(id sema.ExprId, containingCall sema.ExprId) sema.ExprId {
	qa, ok := b.Kind(id).(*hir.QualifiedAccess)
	if !ok || qa.Callee.Kind != hir.RefSuper {
		return id
	}
	label, superType, source := qa.Callee.Label, qa.Callee.SuperType, qa.Callee.Source
	storage := &b.Ctx.TowerDataContext().Values
	lastDispatchReceiver := storage.LastDispatchReceiver()
	implicitReceiver := lastDispatchReceiver
	if label != 0 && lastDispatchReceiver != nil {
		possible := storage.Get(label)
		if len(possible) == 1 && possible[0].Kind == towerdata.DispatchReceiver {
			implicitReceiver = possible[0]
		} else {
			d := simpleCone("Unresolved label", DkUnresolvedLabel)
			if len(possible) >= 2 {
				d = simpleCone("Ambiguous label", DkAmbiguousLabel)
			}
			return b.markSuperReferenceError(id, d, superType, source)
		}
	}
	if implicitReceiver != nil {
		b.AccessMut(id).DispatchReceiver = b.implicitReceiverExpressionOf(implicitReceiver)
	}
	var superTypes []sema.TypeId
	if implicitReceiver != nil && implicitReceiver.Bound.Kind == towerdata.BoundClass {
		superTypes = b.R.Supertypes(implicitReceiver.Bound.Class)
	}
	if containingCall == 0 {
		return b.markSuperReferenceError(id, simpleCone("Super not allowed", DkSuperNotAllowed), superType, source)
	}
	if implicitReceiver == nil || len(superTypes) == 0 {
		receivers := storage.ImplicitReceivers()
		var d ConeDiagnostic
		if n := len(receivers); n > 0 && receivers[n-1].IsInaccessible() {
			d = ConeDiagnostic{Kind: ConeInstanceAccessBeforeSuperCall, Reason: "<super>"}
		} else {
			d = simpleCone("Super not available", DkSuperNotAvailable)
		}
		return b.markSuperReferenceError(id, d, superType, source)
	}
	var result sema.TypeId
	if !isImplicitTypeRef(b.Arena.TypeRef(superType)) {
		// typeResolverTransformer.withBareTypes { transformTypeRef }: super<Generic> names the
		// supertype without its arguments.
		typeRefErrors, diagnostics := len(b.BodyTypeRefErrors), len(b.Diagnostics)
		var actual sema.TypeId
		if declared, ok := b.ResolveTypeRefInBodyWithBareTypes(superType); ok && declared != 0 && !declared.IsError() {
			t := b.FullyExpandedType(declared)
			if classId := t.ClassId(); classId != 0 {
				for _, s := range superTypes {
					corresponding := b.FullyExpandedType(s)
					if corresponding.ClassId() != classId {
						continue
					}
					// superType == correspondingDeclaredSuperType: ConeClassLikeType.equals, which
					// does not read attributes (the abbreviation of class C : Alias()).
					if (len(t.TypeArguments()) == 0 && len(corresponding.TypeArguments()) > 0) || ts.ConeEquals(t, corresponding) {
						actual = corresponding
					}
					break
				}
			}
		}
		if actual != 0 {
			result = actual
		} else {
			// superReference.replaceSuperTypeRef(errorTypeRef): the written type ref and its
			// errors (an unresolved type argument) are gone.
			b.BodyTypeRefErrors = b.BodyTypeRefErrors[:typeRefErrors]
			b.Diagnostics = b.Diagnostics[:diagnostics]
			result = errorTypeOf("Not a super type")
			d := b.Cone(simpleCone("Not a super type", DkNotASupertype))
			b.BodyTypeRefErrors = append(b.BodyTypeRefErrors, TypeRefError{superType, d})
		}
	} else {
		// findTypesForSuperCandidates: also with a single supertype, since a method of Any that
		// the supertype only declares abstractly is Any's.
		result = b.FindTypeForSuperCandidates(superTypes, containingCall, superType, source)
	}
	b.Arena.TypeRef(superType).Ty = result
	b.SetTy(id, result)
	return id
}

func (b *Transformer) markSuperReferenceError(id sema.ExprId, d ConeDiagnostic, superType sema.TypeRefId, source sema.Source) sema.ExprId {
	t := b.ErrorType(&d)
	diag := b.Cone(d)
	b.Arena.TypeRef(superType).Ty = t
	b.SetTy(id, t)
	b.SetCallee(id, hir.Reference{Kind: hir.RefConeError, Name: sema.NewName("<super>"), HasName: true, ConeDiagnostic: diag, Source: source})
	return id
}

// storeTypeFromCallee is typeFromCallee + approximation (storeTypeFromCallee).
func (b *Transformer) storeTypeFromCallee(id sema.ExprId, isLhsOfAssignment bool) {
	t := b.TypeFromCallee(id)
	var approximated sema.TypeId
	var ok bool
	if isLhsOfAssignment {
		approximated, ok = b.ApproximateToSubTypeFinal(t)
	} else {
		approximated, ok = b.ApproximateToSuperTypeIntermediate(t)
	}
	if !ok {
		approximated = t
	}
	b.SetTy(id, approximated)
}

// TypeFromCallee is BodyResolveComponents.typeFromCallee(calleeReference).
func (b *Transformer) TypeFromCallee(id sema.ExprId) sema.TypeId {
	callee := b.CalleeOf(id)
	if callee == nil {
		panic("body: failed to extract type from an expression without callee")
	}
	switch callee.Kind {
	case hir.RefConeError:
		// ConeErrorType(diagnostic).
		tag := sema.ErrOther
		if b.ConeOf(callee.ConeDiagnostic).MakesReceiverUnresolvable() {
			tag = sema.ErrCannotBeResolved
		}
		return sema.ErrorType(sema.ErrorKind{Tag: tag, Text: "error reference"})
	case hir.RefError:
		return errorTypeOf("error reference")
	case hir.RefResolvedNamed:
		return b.TypeFromSymbol(callee.ResolvedSymbol)
	case hir.RefResolvedError:
		return b.TypeFromSymbol(callee.ResolvedError.Symbol)
	case hir.RefThis:
		possible := b.Ctx.TowerDataContext().Values.Get(callee.Label)
		switch len(possible) {
		case 1:
			return possible[0].Type()
		case 0:
			return errorTypeOf("Unresolved this")
		}
		return errorTypeOf("Ambiguous this")
	}
	panic("body: failed to extract type from a callee reference")
}

// TypeFromSymbol is typeFromSymbol.
func (b *Transformer) TypeFromSymbol(symbol hir.ResolvedSymbol) sema.TypeId {
	switch symbol.Kind {
	case hir.SymCallable:
		return b.ReturnTypeOf(symbol.Callable)
	case hir.SymClass:
		return memberscope.DefaultType(symbol.Class)
	}
	return sema.TypeParameterType(symbol.TypeParam, false)
}

// addSmartcastIfNeeded is addSmartcastIfNeeded: smart casts are applied by data flow analysis.
func (b *Transformer) addSmartcastIfNeeded(id sema.ExprId, mode calls.Mode) sema.ExprId {
	if mode.Kind == calls.ModeAssignmentLValue {
		return id
	}
	return b.TransformExpressionUsingSmartcastInfo(id)
}

// transformQualifiedErrorAccessExpression is transformQualifiedErrorAccessExpression. The
// selector is resolved in the mode of the access (transformSelector(this, data)): a lambda
// selector of an argument (foo(Int.{})) is analyzed against its parameter type.
func (b *Transformer) transformQualifiedErrorAccessExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.QualifiedErrorAccess)
	receiver, selector := k.Receiver, k.Selector
	selector = b.TransformExpr(selector, mode)
	receiver = b.transformAsExplicitReceiver(receiver, calls.ReceiverResolution, false)
	k = b.Kind(id).(*hir.QualifiedErrorAccess)
	k.Receiver, k.Selector = receiver, selector
	b.SetTy(id, errorTypeOf("qualified error access"))
	return id
}

// transformErrorExpression is transformExpression for FirErrorExpression: children are
// transformed, the type is an error type.
func (b *Transformer) transformErrorExpression(id sema.ExprId, mode calls.Mode) sema.ExprId {
	b.TransformAnnotationsOf(id)
	k := b.Kind(id).(*hir.ErrorExpr)
	expression, hasNonExpression, nonExpression := k.Expression, k.HasNonExpression, k.NonExpression
	if expression != 0 {
		// transformElement: FirErrorExpressionImpl.transformChildren(transformer, data), the
		// wrapped expression is resolved in the mode of the error expression.
		e2 := b.TransformExpr(expression, mode)
		b.Kind(id).(*hir.ErrorExpr).Expression = e2
	}
	if hasNonExpression {
		s2 := b.TransformStmt(nonExpression, calls.ContextIndependent)
		b.Kind(id).(*hir.ErrorExpr).NonExpression = s2
	}
	// FirErrorExpressionImpl.coneTypeOrNull: the wrapped expression's type ((l1@ l2@ s)() invokes
	// s), else an error type.
	var wrapped sema.TypeId
	if e := b.Kind(id).(*hir.ErrorExpr).Expression; e != 0 {
		wrapped = b.Ty(e)
	}
	if wrapped != 0 {
		b.SetTy(id, wrapped)
	} else if !b.hasResolvedType(id) {
		b.SetTy(id, errorTypeOf("error expression"))
	}
	return id
}

// transformAsExplicitReceiver is transformAsExplicitReceiver.
func (b *Transformer) transformAsExplicitReceiver(id sema.ExprId, mode calls.Mode, isUsedAsGetClassReceiver bool) sema.ExprId {
	isPropertyAccess := false
	if qa, ok := b.Kind(id).(*hir.QualifiedAccess); ok && (qa.Callee.Kind == hir.RefNamed || qa.Callee.Kind == hir.RefSuper) {
		isPropertyAccess = true
	}
	var r sema.ExprId
	if isPropertyAccess {
		r = b.transformQualifiedAccessExpressionImpl(id, mode, true, isUsedAsGetClassReceiver)
	} else {
		r = b.TransformExpr(id, mode)
	}
	if _, isCall := b.Kind(r).(*hir.Call); isCall && b.ResolvedCalleeHasContract(r) {
		return b.addSmartcastIfNeeded(r, mode)
	}
	return r
}

// transformExplicitReceiverOf is transformExplicitReceiverOf: transforms the explicit receiver of
// a qualified access/call; super receivers are resolved against the containing call.
func (b *Transformer) transformExplicitReceiverOf(id sema.ExprId) sema.ExprId {
	receiver := b.ExplicitReceiverOf(id)
	if receiver == 0 {
		return id
	}
	var n sema.ExprId
	if qa, ok := b.Kind(receiver).(*hir.QualifiedAccess); ok && qa.Callee.Kind == hir.RefSuper {
		b.TransformAnnotationsOf(receiver)
		n = b.transformSuperReceiver(receiver, id)
		if t := b.Ty(n); t != 0 && !t.IsError() {
			n = b.TransformExpressionUsingSmartcastInfo(n)
		}
	} else {
		n = b.transformAsExplicitReceiver(receiver, calls.ReceiverResolution, false)
	}
	b.SetExplicitReceiver(id, n)
	return id
}

// transformFunctionCall is transformFunctionCall.
func (b *Transformer) transformFunctionCall(id sema.ExprId, mode calls.Mode) sema.ExprId {
	return b.transformFunctionCallInternal(id, mode, CallRegular)
}

// transformFunctionCallInternal is transformFunctionCallInternal.
func (b *Transformer) transformFunctionCallInternal(id sema.ExprId, mode calls.Mode, callMode CallResolutionMode) sema.ExprId {
	cp := b.CalleeOf(id)
	if cp == nil {
		panic("body: call without callee")
	}
	callee := *cp
	switch callee.Kind {
	case hir.RefResolvedNamed, hir.RefResolvedError, hir.RefConeError, hir.RefError:
		if !b.hasResolvedType(id) {
			b.storeTypeFromCallee(id, false)
		}
	}
	if callee.Kind == hir.RefWithCandidate {
		return id
	}
	if callee.Kind != hir.RefNamed {
		if callee.Kind != hir.RefResolvedNamed && !b.HasArgumentMapping(id) {
			b.transformCallChildrenContextIndependent(id)
		}
		if !b.hasResolvedType(id) {
			b.SetTy(id, errorTypeOf("unresolved callee"))
		}
		return id
	}
	b.TransformAnnotationsOf(id)
	b.transformTypeArgumentsOf(id)
	choosingOption := callMode == CallOptionForAugmentedAssignment
	r := b.Xref(id)
	if !choosingOption {
		b.DFA.EnterCallArguments(b.DfaHost(), r, true, b.lambdaArgumentsOf(id))
		if callMode != CallProvideDelegate {
			b.transformExplicitReceiverOf(id)
		}
		b.DFA.ExitCallExplicitReceiver()
		if mode.Kind == calls.ModeWithExpected && b.Ctx.IsInsideAnnotationContext && b.useArrayLiteralResolution() {
			b.TransformCallArgumentsInsideAnnotationContext(id, mode)
		} else {
			b.transformCallArguments(id, calls.ContextDependent)
		}
		b.DFA.ExitCallArguments(b.DfaHost())
	}
	probe := perfcount.On && callMode == CallRegular && !choosingOption
	start := perfcount.Now()
	result := b.ResolveCallAndSelectCandidate(id, mode)
	var tier0 calls.Tier0Reason
	if probe {
		tier0 = calls.Tier0Classify(b.callHost(), b.Calls.candidateOf(b.Xref(result)), mode, b.lastNumCandidates)
	}
	if !choosingOption {
		b.DFA.EnterFunctionCall(b.DfaHost(), b.Xref(result))
	}
	completed := b.CompleteCall(result, mode, choosingOption)
	if probe {
		recordTier0(tier0, start)
	}
	finalExpr := b.transformToIntegerOperatorCallOrApproximateItIfNeeded(completed, mode)
	if !choosingOption {
		full := mode.ForceFullCompletion()
		// A provideDelegate candidate is dropped when unsuccessful: its receiver is the delegate
		// expression, whose lambdas belong to the delegate inference session.
		if full && callMode != CallProvideDelegate {
			b.analyzeRemainingLambdaArguments(id)
		}
		b.DFA.ExitFunctionCall(b.DfaHost(), b.Xref(finalExpr), true, full)
	}
	// result.addSmartcastIfNeeded(data): a call whose contract tells something about its result
	// is a smart cast expression.
	return b.addSmartcastIfNeeded(finalExpr, mode)
}
