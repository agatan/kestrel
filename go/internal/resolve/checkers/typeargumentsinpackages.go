package checkers

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
	"github.com/agatan/ktrs/go/internal/syntax"
)

// typeArgumentsInPackagesTypeRefChecker is TypeArgumentsInPackagesTypeRefChecker: type arguments
// on the package parts of a qualified type (`part1<Int>.part2.C`). The last package part is an
// error; the others a warning until ForbidUselessTypeArgumentsIn25.
func typeArgumentsInPackagesTypeRefChecker(ctx *Context, t *TypeRefNode, r *Reporter) {
	u, ok := t.TypeRef.Kind.(*hir.UserTypeRef)
	if !ok || t.Ty == 0 || ctx.Tree == nil {
		return
	}
	// coneType.abbreviatedTypeOrSelf.toSymbol(): the class or type alias the type ref names.
	ty := t.Ty
	if a := ty.Attrs(); a != nil && a.Abbreviation != 0 {
		ty = a.Abbreviation
	}
	if ty.Kind() != sema.KClass {
		return
	}
	id := ty.ClassId()
	if id == 0 {
		return
	}
	if _, ok := ctx.classLike(id); !ok {
		return
	}
	hasSymbol := true
	onePackagePartAlreadyMet := false
	for i := len(u.Qualifier) - 1; i >= 0; i-- {
		part := u.Qualifier[i]
		if !hasSymbol {
			if len(part.TypeArguments) > 0 {
				factory := "TYPE_ARGUMENTS_NOT_ALLOWED_WARNING"
				if !onePackagePartAlreadyMet || supports(ctx, FeatureForbidUselessTypeArgumentsIn25) {
					factory = "TYPE_ARGUMENTS_NOT_ALLOWED"
				}
				if source, ok := typeArgumentListSource(ctx.Tree, part); ok {
					r.Report(source, factory, "for packages")
				}
			}
			onePackagePartAlreadyMet = true
			continue
		}
		// getContainingDeclaration: the outer class, none for a top-level one.
		if outer, ok := id.Outer(); ok {
			id = outer
		} else {
			hasSymbol = false
		}
	}
}

// typeArgumentListSource is the TYPE_ARGUMENT_LIST of a qualifier part (the parent of its first
// type projection).
func typeArgumentListSource(tree *syntax.Tree, part hir.QualifierPart) (sema.Source, bool) {
	first := part.TypeArguments[0].Source
	if first.Src.IsNone() {
		return sema.Source{}, false
	}
	list, ok := tree.ParentOK(syntax.NodeID(first.Src))
	if !ok || tree.Kind(list) != syntax.TYPE_ARGUMENT_LIST {
		return sema.Source{}, false
	}
	return sema.RealSource(sema.Src(list)), true
}
