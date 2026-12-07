package rawbuilder

// Port of crates/kestrel_hir_builder/src/types.rs: toFirType, convertKtTypeElement,
// visitTypeProjection, visitAnnotationEntry, extractTypeParameter and addTypeConstraints of
// PsiRawFirBuilder.kt.

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

func (b *builder) toFirOrImplicitType(r ast.KtTypeReference, ok bool) sema.TypeRefId {
	if ok {
		return b.toFirType(r)
	}
	return b.implicitType()
}

func (b *builder) toFirOrUnitType(r ast.KtTypeReference, ok bool) sema.TypeRefId {
	if ok {
		return b.toFirType(r)
	}
	return b.implicitUnitType()
}

// toFirOrErrorType is toFirOrErrorType.
func (b *builder) toFirOrErrorType(r ast.KtTypeReference, ok bool) sema.TypeRefId {
	if ok {
		return b.toFirType(r)
	}
	return b.typeRef(sema.SourceNone, &hir.ErrorTypeRef{Diagnostic: hir.SyntaxDiagnostic("Incomplete code")})
}

// createNoTypeForParameterTypeRef is createNoTypeForParameterTypeRef.
func (b *builder) createNoTypeForParameterTypeRef(parameterSource hir.Source) sema.TypeRefId {
	return b.typeRef(parameterSource, &hir.ErrorTypeRef{Diagnostic: hir.NewDiagnostic(hir.DiagValueParameterWithNoTypeAnnotation, "No type for parameter")})
}

// toFirType is KtTypeReference.toFirType().
func (b *builder) toFirType(typeReference ast.KtTypeReference) sema.TypeRefId {
	t := b.t
	source := b.src(typeReference.Node())
	typeElement, hasElement := typeReference.TypeElement(t)
	_, isNullable := typeElement.Nullable(t)
	isNullable = hasElement && isNullable
	allModifierLists := collect(typeReference.AllModifierLists(t))
	unwrapped, hasUnwrapped := typeElement, hasElement
	for hasUnwrapped {
		n, ok := unwrapped.Nullable(t)
		if !ok {
			break
		}
		allModifierLists = append(allModifierLists, collect(n.AllModifierLists(t))...)
		unwrapped, hasUnwrapped = n.InnerType(t)
	}
	var kind hir.TypeRefKind
	incomplete := func() hir.TypeRefKind {
		return &hir.ErrorTypeRef{Diagnostic: hir.SyntaxDiagnostic("Incomplete code")}
	}
	if !hasUnwrapped {
		kind = incomplete()
	} else {
		switch t.Kind(unwrapped.Node()) {
		case syntax.DYNAMIC_TYPE:
			kind = &hir.DynamicTypeRef{Nullable: isNullable}
		case syntax.USER_TYPE:
			user := ast.KtUserType(unwrapped.Node())
			if reference, ok := user.ReferenceExpression(t); ok {
				kind = b.convertKtTypeElement(isNullable, user, reference)
			} else {
				var partially sema.TypeRefId
				if qualifier, ok := user.Qualifier(t); ok {
					if reference, ok := qualifier.ReferenceExpression(t); ok {
						qs := b.src(qualifier.Node())
						k := b.convertKtTypeElement(false, qualifier, reference)
						partially = b.typeRef(qs, k)
					}
				}
				kind = &hir.ErrorTypeRef{Diagnostic: hir.SyntaxDiagnostic("Incomplete user type"), PartiallyResolved: partially}
			}
		case syntax.FUNCTION_TYPE:
			functionType := ast.KtFunctionType(unwrapped.Node())
			isSuspend := false
			for _, m := range allModifierLists {
				if m.HasModifier(t, syntax.SUSPEND_KEYWORD) {
					isSuspend = true
				}
			}
			var receiver sema.TypeRefId
			if r, ok := functionType.ReceiverTypeReference(t); ok {
				receiver = b.toFirType(r)
			}
			returnType := b.toFirOrErrorType(functionType.ReturnTypeReference(t))
			var parameters []hir.FunctionTypeParameter
			for _, valueParameter := range collect(functionType.Parameters(t)) {
				parameterSource := b.src(valueParameter.Node())
				var typeRef sema.TypeRefId
				if r, ok := valueParameter.TypeReference(t); ok {
					typeRef = b.toFirType(r)
				} else {
					typeRef = b.createNoTypeForParameterTypeRef(parameterSource)
				}
				var name sema.Name
				if n, ok := valueParameter.Name(t); ok {
					name = sema.NewName(n)
				}
				parameters = append(parameters, hir.FunctionTypeParameter{Name: name, TypeRef: typeRef, Source: parameterSource})
			}
			var contextParameters []sema.TypeRefId
			if list, ok := functionType.ContextParameterList(t); ok {
				for _, receiver := range collect(list.ContextReceivers(t)) {
					if r, ok := receiver.TypeReference(t); ok {
						contextParameters = append(contextParameters, b.toFirType(r))
					}
				}
				for _, parameter := range collect(list.ContextParameters(t)) {
					if r, ok := parameter.TypeReference(t); ok {
						contextParameters = append(contextParameters, b.toFirType(r))
					}
				}
			}
			kind = &hir.FunctionTypeRef{Receiver: receiver, ContextParameters: contextParameters, Parameters: parameters,
				ReturnType: returnType, IsSuspend: isSuspend, Nullable: isNullable}
		case syntax.INTERSECTION_TYPE:
			intersection := ast.KtIntersectionType(unwrapped.Node())
			left := b.toFirOrErrorType(intersection.LeftTypeRef(t))
			right := b.toFirOrErrorType(intersection.RightTypeRef(t))
			kind = &hir.IntersectionTypeRef{Left: left, Right: right, Nullable: isNullable}
		case syntax.UNION_TYPE:
			union := ast.KtUnionType(unwrapped.Node())
			var types []sema.TypeRefId
			for _, r := range collect(union.Types(t)) {
				types = append(types, b.toFirType(r))
			}
			kind = &hir.UnionTypeRef{Types: types, Nullable: isNullable}
		default:
			// KtNullableType without inner type.
			kind = incomplete()
		}
	}
	id := b.typeRef(source, kind)
	var annotations []sema.ExprId
	for _, modifierList := range allModifierLists {
		for _, entry := range collect(modifierList.AnnotationEntries(t)) {
			annotations = append(annotations, b.visitAnnotationEntry(entry))
		}
	}
	b.arena.TypeRefs[id.Idx()].Annotations = annotations
	return id
}

// convertKtTypeElement is convertKtTypeElement.
func (b *builder) convertKtTypeElement(isNullable bool, userType ast.KtUserType, reference ast.KtSimpleNameExpression) hir.TypeRefKind {
	t := b.t
	var qualifier []hir.QualifierPart
	q, hasQ := userType, true
	r, hasR := reference, true
	for hasQ && hasR {
		typeArguments := b.appendTypeArguments(collect(q.TypeArguments(t)))
		qualifier = append(qualifier, hir.QualifierPart{Name: sema.Identifier(r.ReferencedName(t)), Source: b.src(r.Node()), TypeArguments: typeArguments})
		q, hasQ = q.Qualifier(t)
		if hasQ {
			r, hasR = q.ReferenceExpression(t)
		}
	}
	for i, j := 0, len(qualifier)-1; i < j; i, j = i+1, j-1 {
		qualifier[i], qualifier[j] = qualifier[j], qualifier[i]
	}
	return alloc(&b.slabs.UserTypeRef, hir.UserTypeRef{Qualifier: qualifier, Nullable: isNullable})
}

// appendTypeArguments is appendTypeArguments.
func (b *builder) appendTypeArguments(args []ast.KtTypeProjection) []hir.TypeProjectionRef {
	if len(args) == 0 {
		return nil
	}
	out := make([]hir.TypeProjectionRef, len(args))
	for i, a := range args {
		out[i] = b.visitTypeProjection(a)
	}
	return out
}

// visitTypeProjection is visitTypeProjection.
func (b *builder) visitTypeProjection(typeProjection ast.KtTypeProjection) hir.TypeProjectionRef {
	t := b.t
	projectionKind := typeProjection.ProjectionKind(t)
	projectionSource := b.src(typeProjection.Node())
	if projectionKind == ast.ProjectionStar {
		return hir.TypeProjectionRef{Kind: hir.ProjStar, Source: projectionSource}
	}
	typeReference, hasRef := typeProjection.TypeReference(t)
	inCall := false
	if p, ok := t.ParentOK(typeProjection.Node()); ok && t.Kind(p) == syntax.TYPE_ARGUMENT_LIST {
		if g, ok := t.ParentOK(p); ok && t.Kind(g) == syntax.CALL_EXPRESSION {
			inCall = true
		}
	}
	if inCall && hasRef && typeReference.IsPlaceholder(t) {
		return hir.TypeProjectionRef{Kind: hir.ProjPlaceholder, Source: projectionSource}
	}
	firType := b.toFirOrErrorType(typeReference, hasRef)
	switch projectionKind {
	case ast.ProjectionIn:
		return hir.TypeProjectionRef{Kind: hir.ProjIn, TypeRef: firType, Source: projectionSource}
	case ast.ProjectionOut:
		return hir.TypeProjectionRef{Kind: hir.ProjOut, TypeRef: firType, Source: projectionSource}
	}
	return hir.TypeProjectionRef{Kind: hir.ProjInvariant, TypeRef: firType, Source: projectionSource}
}

// ---------------------------------------------------------------------------- annotations

// convertAnnotationEntries is KtAnnotated.extractAnnotationsTo(container).
func (b *builder) convertAnnotationEntries(entries []ast.KtAnnotationEntry) []sema.ExprId {
	if len(entries) == 0 {
		return nil
	}
	out := make([]sema.ExprId, len(entries))
	for i, e := range entries {
		out[i] = b.visitAnnotationEntry(e)
	}
	return out
}

// extractAnnotations converts the annotation entries of a modifier list owner.
func (b *builder) extractAnnotations(entries ast.Seq[ast.KtAnnotationEntry]) []sema.ExprId {
	return b.convertAnnotationEntries(collect(entries))
}

var useSiteTargets = map[ast.AnnotationUseSiteTarget]hir.AnnotationUseSiteTarget{
	ast.UseSiteAll: hir.TargetAll, ast.UseSiteField: hir.TargetField, ast.UseSiteFile: hir.TargetFile,
	ast.UseSiteProperty: hir.TargetProperty, ast.UseSitePropertyGetter: hir.TargetPropertyGetter,
	ast.UseSitePropertySetter: hir.TargetPropertySetter, ast.UseSiteReceiver: hir.TargetReceiver,
	ast.UseSiteConstructorParameter: hir.TargetConstructorParameter, ast.UseSiteSetterParameter: hir.TargetSetterParameter,
	ast.UseSitePropertyDelegateField: hir.TargetPropertyDelegateField,
}

// visitAnnotationEntry is visitAnnotationEntry.
func (b *builder) visitAnnotationEntry(annotationEntry ast.KtAnnotationEntry) sema.ExprId {
	t := b.t
	var id sema.ExprId
	b.withForcedLocalContext(func() {
		useSiteTarget := hir.TargetNone
		if u, ok := annotationEntry.UseSiteTarget(t); ok {
			if target, ok := u.AnnotationUseSiteTarget(t); ok {
				useSiteTarget = useSiteTargets[target]
			}
		}
		isError := false
		if p, ok := t.ParentOK(annotationEntry.Node()); ok && useSiteTarget == hir.TargetAll && t.Kind(p) == syntax.ANNOTATION {
			isError = true
		}
		typeRef := b.toFirOrErrorType(annotationEntry.TypeReference(t))
		var arguments []hir.Argument
		argumentsBody := b.withBodyArena(func() { arguments = b.extractArguments((annotationEntry.ValueArguments(t))) })
		callee := nNoAnnotationName
		if u, ok := b.tr(typeRef).Kind.(*hir.UserTypeRef); ok && len(u.Qualifier) > 0 {
			callee = u.Qualifier[len(u.Qualifier)-1].Name
		}
		calleeSource := sema.SourceNone
		if r, ok := annotationEntry.TypeReference(t); ok {
			if el, ok := r.TypeElement(t); ok {
				if u, ok := el.User(t); ok {
					if ref, ok := u.ReferenceExpression(t); ok {
						calleeSource = b.src(ref.Node())
					}
				}
			}
		}
		typeArguments := b.appendTypeArguments(collect(annotationEntry.TypeArguments(t)))
		var errDiag *hir.Diagnostic
		if isError {
			d := hir.NewDiagnostic(hir.DiagMultipleAnnotationWithAllTarget, "Multiple annotation syntax with @all use-site target is forbidden")
			errDiag = &d
		}
		id = b.expr(b.src(annotationEntry.Node()), alloc(&b.slabs.AnnotationCall, hir.AnnotationCall{UseSiteTarget: useSiteTarget, TypeRef: typeRef, Callee: callee,
			CalleeSource: calleeSource, Arguments: arguments, ArgumentsBody: argumentsBody, TypeArguments: typeArguments, Error: errDiag}))
	})
	return id
}

// useSiteTargetOf is the useSiteTarget of an annotation call.
func (b *builder) useSiteTargetOf(annotation sema.ExprId) hir.AnnotationUseSiteTarget {
	if a, ok := b.e(annotation).Kind.(*hir.AnnotationCall); ok {
		return a.UseSiteTarget
	}
	return hir.TargetNone
}

// filterUseSiteTarget is filterUseSiteTarget(target): copies of the annotations with the
// target, with a FromUseSiteTarget source.
func (b *builder) filterUseSiteTarget(annotations []sema.ExprId, target hir.AnnotationUseSiteTarget) []sema.ExprId {
	var out []sema.ExprId
	for _, a := range annotations {
		if b.useSiteTargetOf(a) == target {
			cp := *b.e(a)
			if call, ok := cp.Kind.(*hir.AnnotationCall); ok {
				c := *call
				cp.Kind = &c
			}
			cp.Source = cp.Source.WithKind(sema.DFromUseSiteTarget)
			b.arena.Exprs = append(b.arena.Exprs, cp)
			out = append(out, sema.ExprIdOf(len(b.arena.Exprs)-1))
		}
	}
	return out
}

// ---------------------------------------------------------------------------- type parameters

// convertTypeParameters is convertTypeParameters.
func (b *builder) convertTypeParameters(params ast.Seq[ast.KtTypeParameter]) []sema.DeclId {
	var out []sema.DeclId
	for _, p := range collect(params) {
		out = append(out, b.extractTypeParameter(p))
	}
	return out
}

// typeConstraintsOf are the type constraints of any type parameter list owner node.
func typeConstraintsOf(t *syntax.Tree, owner syntax.NodeID) []ast.KtTypeConstraint {
	for c, e := owner+1, t.SubtreeEnd(owner); c < e; c = t.SubtreeEnd(c) {
		if t.Kind(c) == syntax.TYPE_CONSTRAINT_LIST {
			return collect(ast.KtTypeConstraintList(c).Constraints(t))
		}
	}
	return nil
}

// extractTypeParameter is extractTypeParameter.
func (b *builder) extractTypeParameter(parameter ast.KtTypeParameter) sema.DeclId {
	t := b.t
	parameterName := safeName(parameter.Name(t))
	annotations := b.extractAnnotations(parameter.AnnotationEntries(t))
	var bounds []sema.TypeRefId
	if extendsBound, ok := parameter.ExtendsBound(t); ok {
		bounds = append(bounds, b.toFirType(extendsBound))
	}
	var constraintAnnotations []sema.ExprId
	// getStrictParentOfType<KtTypeParameterListOwner>(): the owner of the parameter list.
	if l, ok := t.ParentOK(parameter.Node()); ok && t.Kind(l) == syntax.TYPE_PARAMETER_LIST {
		if owner, ok := t.ParentOK(l); ok {
			var constraints []ast.KtTypeConstraint
			for _, c := range typeConstraintsOf(t, owner) {
				if n, ok := c.SubjectTypeParameterName(t); ok && sema.Identifier(n.ReferencedName(t)) == parameterName {
					constraints = append(constraints, c)
				}
			}
			bounds, constraintAnnotations = b.addTypeConstraints(constraints, bounds, constraintAnnotations)
			// addDefaultBoundIfNecessary
			if len(bounds) == 0 {
				bounds = append(bounds, b.typeRef(sema.SourceNone, &hir.ImplicitNullableAnyTypeRef{}))
			}
		}
	}
	var modifiers hir.Modifiers
	reified := parameter.HasModifier(t, syntax.REIFIED_KEYWORD)
	if reified {
		modifiers.Set(hir.ModReified)
	}
	variance := sema.Invariant
	switch parameter.Variance(t) {
	case ast.InVariance:
		variance = sema.In
	case ast.OutVariance:
		variance = sema.Out
	}
	return b.decl(hir.Decl{Source: b.src(parameter.Node()), Name: parameterName, Modifiers: modifiers, Annotations: annotations,
		Kind: alloc(&b.slabs.TypeParameterDecl, hir.TypeParameterDecl{Bounds: bounds, IsReified: reified, Variance: variance, ConstraintAnnotations: constraintAnnotations})})
}

// addTypeConstraints is addTypeConstraints.
func (b *builder) addTypeConstraints(constraints []ast.KtTypeConstraint, bounds []sema.TypeRefId, constraintAnnotations []sema.ExprId) ([]sema.TypeRefId, []sema.ExprId) {
	t := b.t
	for _, constraint := range constraints {
		bounds = append(bounds, b.toFirOrErrorType(constraint.BoundTypeReference(t)))
		for _, entry := range constraint.AnnotationEntries(t) {
			id := b.visitAnnotationEntry(entry)
			// buildErrorAnnotationCall with AnnotationInWhereClause.
			if a, ok := b.e(id).Kind.(*hir.AnnotationCall); ok {
				d := hir.NewDiagnostic(hir.DiagAnnotationInWhereClause, "Type parameter annotations are not allowed inside where clauses")
				a.Error = &d
			}
			constraintAnnotations = append(constraintAnnotations, id)
		}
	}
	return bounds, constraintAnnotations
}

// safeName is KtPsiUtil.safeName / nameAsSafeName.
func safeName(name string, ok bool) sema.Name {
	if ok {
		return sema.Identifier(name)
	}
	return nNoNameProvided
}

// collect materializes a node sequence.
func collect[T ~uint32](s ast.Seq[T]) []T {
	var out []T
	for {
		x, ok := s.Next()
		if !ok {
			return out
		}
		out = append(out, x)
	}
}

// first is the first element of a node sequence.
func first[T ~uint32](s ast.Seq[T]) (T, bool) { return s.Next() }
