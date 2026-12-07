package resolver

// Sym is checkers::context::Sym: a class-like, callable or type parameter symbol (one field
// set).

import "github.com/agatan/kestrel/internal/sema"

type Sym struct {
	Class    sema.ClassSymbol
	Callable sema.CallableSymbol
	Param    sema.TypeParamId
}

func ClassSym(c sema.ClassSymbol) Sym         { return Sym{Class: c} }
func CallableSym(c sema.CallableSymbol) Sym   { return Sym{Callable: c} }
func TypeParameterSym(p sema.TypeParamId) Sym { return Sym{Param: p} }
func (s Sym) IsNone() bool                    { return s.Class == 0 && s.Callable == 0 && s.Param == 0 }

// SymOf is the Sym of a declaration symbol.
func SymOf(d DeclSymbol) Sym {
	switch d.Kind {
	case DeclClass:
		return ClassSym(d.Class)
	case DeclCallable:
		return CallableSym(d.Callable)
	case DeclTypeParameter:
		return TypeParameterSym(d.Param)
	}
	return Sym{}
}
