package checkers

// Port of crates/kestrel_resolve/src/checkers/header_types.rs: the resolved types of nested type
// refs. FIR replaces every type ref of a declaration header by a FirResolvedTypeRef (nested
// type arguments included); kestrel keeps header type refs unresolved and stores the resolved
// type of the outermost ref in the symbol, so the types of nested refs are recovered by
// matching the type ref structure with the resolved type (ConeClassLikeType arguments of
// Outer<A>.Inner<B> are [B, A]; function types are FunctionN<context..., receiver,
// parameters..., return>; type alias types keep the written arguments in the abbreviation).

import (
	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type nestedType struct {
	id sema.TypeRefId
	ty sema.TypeId
}

func argType(args []sema.Projection, i int) sema.TypeId {
	if i < 0 || i >= len(args) {
		return 0
	}
	t, _ := args[i].TypeOrNone()
	return t
}

func typeArgs(t sema.TypeId) []sema.Projection {
	if t == 0 {
		return nil
	}
	return t.TypeArguments()
}

// nestedTypes are the nested type refs of id (type arguments, function type parts,
// intersection operands) with their resolved types, in source order.
func nestedTypes(a Arena, id sema.TypeRefId, ty sema.TypeId) []nestedType {
	var out []nestedType
	switch k := a.TypeRef(id).Kind.(type) {
	case *hir.UserTypeRef:
		// Written arguments: the abbreviation of an expanded type alias, else the type.
		var args []sema.Projection
		if ty != 0 {
			written := ty.LowerBoundIfFlexible()
			if ab := ts.Attributes(written).Abbreviation; ab != 0 {
				written = ab
			}
			args = written.TypeArguments()
		}
		// Arguments of the last part come first, then those of the outer parts.
		index := 0
		perPart := make([][]nestedType, len(k.Qualifier))
		for p := len(k.Qualifier) - 1; p >= 0; p-- {
			for _, x := range k.Qualifier[p].TypeArguments {
				resolved := argType(args, index)
				index++
				switch x.Kind {
				case hir.ProjInvariant, hir.ProjIn, hir.ProjOut:
					perPart[p] = append(perPart[p], nestedType{x.TypeRef, resolved})
				}
			}
		}
		for _, p := range perPart {
			out = append(out, p...)
		}
	case *hir.FunctionTypeRef:
		args := typeArgs(ty)
		i := 0
		for _, c := range k.ContextParameters {
			out = append(out, nestedType{c, argType(args, i)})
			i++
		}
		if k.Receiver != 0 {
			out = append(out, nestedType{k.Receiver, argType(args, i)})
			i++
		}
		for _, p := range k.Parameters {
			out = append(out, nestedType{p.TypeRef, argType(args, i)})
			i++
		}
		out = append(out, nestedType{k.ReturnType, argType(args, len(args)-1)})
	case *hir.IntersectionTypeRef:
		var left sema.TypeId
		if ty != 0 && ty.Kind() == sema.KDefinitelyNotNull {
			left = ty.Value().Lower
		}
		out = append(out, nestedType{k.Left, left}, nestedType{k.Right, 0})
	case *hir.UnionTypeRef:
		for _, t := range k.Types {
			out = append(out, nestedType{t, 0})
		}
	case *hir.GeneratedTypeRef:
		targs := typeArgs(ty)
		for i, x := range k.Args {
			out = append(out, nestedType{x, argType(targs, i)})
		}
	}
	return out
}
