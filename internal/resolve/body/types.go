package body

// Type refs of body arenas (FirAbstractBodyResolveTransformerDispatcher.transformTypeRef),
// via crates/kestrel_resolve/src/body/types.rs: resolved with the classifier scopes of the current
// tower position and stored in TypeRef.Ty; diagnostics of error type refs go to the resolved
// body.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

// ResolveTypeRefInBody resolves a type ref of the current arena; false for implicit type refs.
func (b *Transformer) ResolveTypeRefInBody(id sema.TypeRefId) (sema.TypeId, bool) {
	return b.resolveTypeRefImpl(id, false, false)
}

// ResolveTypeRefInBodyWithBareTypes is withBareTypes { transformTypeRef } (is/as right-hand
// sides).
func (b *Transformer) ResolveTypeRefInBodyWithBareTypes(id sema.TypeRefId) (sema.TypeId, bool) {
	return b.resolveTypeRefImpl(id, true, false)
}

// ResolveTypeRefOfIsOperator is withBareTypes { withIsOperandOfIsOperator { transformTypeRef } }.
func (b *Transformer) ResolveTypeRefOfIsOperator(id sema.TypeRefId) (sema.TypeId, bool) {
	return b.resolveTypeRefImpl(id, true, true)
}

func (b *Transformer) resolveTypeRefImpl(id sema.TypeRefId, bare, isOperand bool) (sema.TypeId, bool) {
	if b.BodyId == 0 {
		panic(fmt.Sprintf("body: type ref %v of the file arena resolved by body resolution", id))
	}
	tr := b.Arena.TypeRef(id)
	if tr.Ty != 0 {
		return tr.Ty, true
	}
	if _, ok := tr.Kind.(*hir.ImplicitTypeRef); ok {
		return 0, false
	}
	scopes := b.Ctx.CurrentClassifierScopes()
	if g, ok := tr.Kind.(*hir.GeneratedTypeRef); ok {
		if local, ok := b.localClassOfGeneratedType(g.Class, scopes); ok {
			args := make([]sema.Projection, 0, len(g.Args))
			for _, a := range append([]sema.TypeRefId(nil), g.Args...) {
				t, ok := b.resolveTypeRefImpl(a, bare, isOperand)
				if !ok {
					return 0, false
				}
				args = append(args, sema.Projection{Kind: sema.ProjInvariant, Type: t})
			}
			t := sema.ClassType(local.ClassId(), args, false)
			b.Arena.TypeRef(id).Ty = t
			return t, true
		}
	}
	classes := append([]sema.ClassSymbol(nil), b.Ctx.ContainingClassDeclarations...)
	tres := resolver.NewBodyTypeResolver(b.R, b.Session, b.FileIdx, &b.Arena, localSymbolList(b.LocalSymbols))
	tres.BareTypesAllowed = bare
	tres.IsOperandOfIsOperator = isOperand
	resolved, ok := tres.ResolveTypeRef(&resolver.TypeResolutionConfiguration{Scopes: scopes, ContainingClasses: classes}, id)
	// annotationTypeRef.coneType of the type annotations.
	for _, a := range tres.TypeAnnotationClasses {
		if e := b.E(a.Expr); e.Ty == 0 {
			e.Ty = sema.ClassType(a.Class, nil, false)
		}
	}
	real := b.Arena.TypeRef(id).Source.IsReal()
	if real {
		b.Diagnostics = append(b.Diagnostics, tres.Diagnostics...)
	}
	if ok {
		b.Arena.TypeRef(id).Ty = resolved.Type
	}
	// transformTypeRef: resolvedTypeRef.transformAnnotations(...). Not those of the copies the
	// raw builder makes of a type ref.
	if !b.DeferTypeAnnotations && real {
		var annotations []sema.ExprId
		typeRefAnnotations(func(t sema.TypeRefId) *hir.TypeRef { return b.Arena.TypeRef(t) }, id, &annotations)
		b.transformTypeAnnotations(annotations)
	}
	if !ok {
		return 0, false
	}
	return resolved.Type, true
}

// transformTypeAnnotations resolves annotation calls of type refs (or receivers, type
// parameters) of the current arena.
func (b *Transformer) transformTypeAnnotations(annotations []sema.ExprId) {
	old := b.DeferTypeAnnotations
	b.DeferTypeAnnotations = false
	for _, a := range annotations {
		if _, ok := b.Kind(a).(*hir.AnnotationCall); ok {
			b.TransformExpr(a, calls.ContextIndependent)
		}
	}
	b.DeferTypeAnnotations = old
}

// localClassOfGeneratedType is the local class a generated type ref names: the one visible in
// scopes (the innermost declaration of that name), else the last one created.
func (b *Transformer) localClassOfGeneratedType(class sema.ClassId, scopes []resolver.Scope) (sema.ClassSymbol, bool) {
	if !class.IsLocal() {
		return 0, false
	}
	candidates := b.LocalClassesByHirId[class]
	if len(candidates) == 0 {
		return 0, false
	}
	for i := range scopes {
		if scopes[i].Kind != resolver.ScopeLocalClassifiers {
			continue
		}
		for _, c := range resolver.LocalClassifierClasses(&scopes[i]) {
			for _, x := range candidates {
				if x == c {
					return c, true
				}
			}
		}
	}
	return candidates[len(candidates)-1], true
}
