package checkers

// Port of crates/kestrel_resolve/src/checkers/effective_visibility (kotlinc 2.4.21
// EffectiveVisibility.kt and the effective visibility computation of FirStatusResolver).

import (
	"fmt"

	"github.com/agatan/kestrel/internal/resolve/calls"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
)

type evKind uint8

const (
	evPrivateInClass evKind = iota
	evLocal
	evUnknown
	evPrivateInFile
	evPublic
	evInternal
	evPackagePrivate
	evProtected
	evProtectedBound
	evInternalProtected
	evInternalProtectedBound
)

// effectiveVisibility is EffectiveVisibility; Container (0: none) is the protected container of
// Protected and InternalProtected.
type effectiveVisibility struct {
	Kind      evKind
	Container sema.ClassId
}

type permissiveness uint8

const (
	permLess permissiveness = iota
	permSame
	permMore
	permUnknown
)

func ev(k evKind) effectiveVisibility { return effectiveVisibility{Kind: k} }

func isProtectedKind(k evKind) bool { return k == evProtected || k == evInternalProtected }

func (a effectiveVisibility) relation(o effectiveVisibility, sub func(sema.ClassId, sema.ClassId) bool) permissiveness {
	switch a.Kind {
	case evPrivateInClass, evLocal:
		if a == o || o.Kind == evPrivateInClass || o.Kind == evLocal {
			return permSame
		}
		return permLess
	case evUnknown:
		if o.Kind == evUnknown {
			return permSame
		}
		return permUnknown
	case evPrivateInFile:
		switch o.Kind {
		case evPrivateInFile:
			return permSame
		case evPrivateInClass, evLocal:
			return permMore
		}
		return permLess
	case evPublic:
		switch o.Kind {
		case evPublic:
			return permSame
		case evUnknown:
			return permUnknown
		}
		return permMore
	case evInternal, evPackagePrivate:
		switch o.Kind {
		case evPublic:
			return permLess
		case evPrivateInClass, evPrivateInFile, evLocal, evInternalProtectedBound, evInternalProtected:
			return permMore
		}
		if o == a {
			return permSame
		}
		return permUnknown
	case evProtected:
		switch o.Kind {
		case evPublic:
			return permLess
		case evPrivateInClass, evPrivateInFile, evLocal, evProtectedBound, evInternalProtectedBound:
			return permMore
		case evProtected:
			return containerRelation(a.Container, o.Container, sub)
		case evInternalProtected:
			switch containerRelation(a.Container, o.Container, sub) {
			case permSame, permMore:
				return permMore
			}
			return permUnknown
		}
		return permUnknown
	case evProtectedBound:
		switch o.Kind {
		case evPublic, evProtected:
			return permLess
		case evPrivateInClass, evPrivateInFile, evLocal, evInternalProtectedBound:
			return permMore
		case evProtectedBound:
			return permSame
		}
		return permUnknown
	case evInternalProtected:
		switch o.Kind {
		case evPublic, evInternal, evPackagePrivate:
			return permLess
		case evPrivateInClass, evPrivateInFile, evLocal, evInternalProtectedBound:
			return permMore
		case evInternalProtected:
			return containerRelation(a.Container, o.Container, sub)
		case evProtected:
			switch containerRelation(a.Container, o.Container, sub) {
			case permSame, permLess:
				return permLess
			}
			return permUnknown
		}
		return permUnknown
	case evInternalProtectedBound:
		switch o.Kind {
		case evPrivateInClass, evPrivateInFile, evLocal:
			return permMore
		case evInternalProtectedBound:
			return permSame
		case evUnknown:
			return permUnknown
		}
		return permLess
	}
	panic(fmt.Sprintf("checkers: effective visibility kind %d", a.Kind))
}

func (a effectiveVisibility) lowerBound(o effectiveVisibility, sub func(sema.ClassId, sema.ClassId) bool) effectiveVisibility {
	switch a.Kind {
	case evInternal, evPackagePrivate:
		switch o.Kind {
		case evPublic:
			return a
		case evProtected:
			return effectiveVisibility{evInternalProtected, o.Container}
		case evUnknown:
			return ev(evLocal)
		case evProtectedBound:
			return ev(evInternalProtectedBound)
		}
		return o
	case evProtected:
		switch o.Kind {
		case evPublic:
			return a
		case evPrivateInClass, evPrivateInFile, evLocal, evProtectedBound, evInternalProtectedBound:
			return o
		case evProtected:
			switch a.relation(o, sub) {
			case permSame, permLess:
				return a
			case permMore:
				return o
			}
			return ev(evProtectedBound)
		case evInternalProtected:
			if a.relation(o, sub) == permMore {
				return o
			}
			return ev(evInternalProtectedBound)
		case evInternal, evPackagePrivate:
			return effectiveVisibility{evInternalProtected, a.Container}
		}
		return ev(evLocal)
	case evProtectedBound:
		switch o.Kind {
		case evPublic, evProtected:
			return a
		case evInternal, evPackagePrivate, evInternalProtected:
			return ev(evInternalProtectedBound)
		case evUnknown:
			return ev(evLocal)
		}
		return o
	case evInternalProtected:
		switch o.Kind {
		case evPublic, evInternal, evPackagePrivate:
			return a
		case evProtected, evInternalProtected:
			switch a.relation(o, sub) {
			case permSame, permLess:
				return a
			case permMore:
				return o
			}
			return ev(evInternalProtectedBound)
		case evProtectedBound:
			return ev(evInternalProtectedBound)
		case evUnknown:
			return ev(evLocal)
		}
		return o
	}
	switch a.relation(o, sub) {
	case permSame, permLess:
		return a
	case permMore:
		return o
	}
	return ev(evPrivateInClass)
}

func (a effectiveVisibility) toVisibility() sema.Visibility {
	switch a.Kind {
	case evPrivateInClass, evPrivateInFile, evPackagePrivate, evInternalProtected, evInternalProtectedBound:
		return sema.Private
	case evLocal:
		return sema.LocalVisibility
	case evUnknown:
		return sema.UnknownVisibility
	case evPublic:
		return sema.Public
	case evInternal:
		return sema.Internal
	}
	return sema.Protected
}

func (a effectiveVisibility) render() string {
	container := func() string {
		if a.Container == 0 {
			return "?"
		}
		return a.Container.String()
	}
	switch a.Kind {
	case evPrivateInClass:
		return "private-in-class"
	case evLocal:
		return "local"
	case evUnknown:
		return "unknown"
	case evPrivateInFile:
		return "private-in-file"
	case evPublic:
		return "public"
	case evInternal:
		return "internal"
	case evPackagePrivate:
		return "public/*package*/"
	case evProtected:
		return "protected (in " + container() + ")"
	case evProtectedBound:
		return "protected (in different classes)"
	case evInternalProtected:
		return "internal & protected (in " + container() + ")"
	}
	return "internal & protected (in different classes)"
}

func containerRelation(f, s sema.ClassId, sub func(sema.ClassId, sema.ClassId) bool) permissiveness {
	if f == 0 || s == 0 {
		return permUnknown
	}
	switch {
	case f == s:
		return permSame
	case sub(f, s):
		return permLess
	case sub(s, f):
		return permMore
	}
	return permUnknown
}

// toEffectiveVisibility is Visibility.toEffectiveVisibility(container, forClass).
func toEffectiveVisibility(v sema.Visibility, container sema.ClassId, forClass bool) effectiveVisibility {
	switch v {
	case sema.PrivateToThis:
		return ev(evPrivateInClass)
	case sema.Private:
		if container == 0 && forClass {
			return ev(evPrivateInFile)
		}
		return ev(evPrivateInClass)
	case sema.Protected, sema.ProtectedAndPackage:
		return effectiveVisibility{evProtected, container}
	case sema.PackagePrivate:
		return ev(evPackagePrivate)
	case sema.Internal:
		return ev(evInternal)
	case sema.Public:
		return ev(evPublic)
	case sema.LocalVisibility:
		return ev(evLocal)
	}
	return ev(evUnknown)
}

// compareVisibility is Visibility.compareTo (false: incomparable).
func compareVisibility(a, b sema.Visibility) (int, bool) {
	isPrivate := func(v sema.Visibility) bool { return v == sema.Private || v == sema.PrivateToThis }
	switch {
	case a == b:
		return 0, true
	case a == sema.PackagePrivate:
		if isPrivate(b) {
			return 1, true
		}
		return -1, true
	case a == sema.ProtectedAndPackage && b == sema.Internal:
		return 0, false
	case a == sema.ProtectedAndPackage:
		if isPrivate(b) {
			return 1, true
		}
		return -1, true
	}
	rank := func(v sema.Visibility) int {
		switch v {
		case sema.PrivateToThis, sema.Private:
			return 0
		case sema.Internal, sema.Protected:
			return 1
		case sema.Public:
			return 2
		}
		return -1
	}
	x, y := rank(a), rank(b)
	if x < 0 || y < 0 || x == y {
		return 0, false
	}
	return x - y, true
}

// starType is the star-projected type of a class (nil arguments when the class is unknown).
func starType(ctx *Context, id sema.ClassId) (sema.TypeId, bool) {
	s, ok := ctx.classLike(id)
	if !ok {
		return 0, false
	}
	args := make([]sema.Projection, len(s.Data().TypeParameters))
	return sema.ClassType(id, args, false), true
}

// isSubclass is isSubtypeOfClass on the star-projected class types.
func isSubclass(ctx *Context, sub, sup sema.ClassId) bool {
	a, ok1 := starType(ctx, sub)
	b, ok2 := starType(ctx, sup)
	return ok1 && ok2 && isSubtypeOf(ctx, a, b)
}

func (ctx *Context) evRelation(a, b effectiveVisibility) permissiveness {
	return a.relation(b, func(x, y sema.ClassId) bool { return isSubclass(ctx, x, y) })
}

func (ctx *Context) evLowerBound(a, b effectiveVisibility) effectiveVisibility {
	return a.lowerBound(b, func(x, y sema.ClassId) bool { return isSubclass(ctx, x, y) })
}

// classEffectiveVisibility is FirClassLikeSymbol.effectiveVisibility (false: status not resolved).
func classEffectiveVisibility(ctx *Context, class sema.ClassSymbol) (effectiveVisibility, bool) {
	id := class.ClassId()
	if id.IsLocal() {
		return ev(evLocal), true
	}
	status, ok := class.Data().Status.Get()
	if !ok {
		return effectiveVisibility{}, false
	}
	parent := ev(evPublic)
	outer, hasOuter := id.Outer()
	if hasOuter {
		o, ok := ctx.classLike(outer)
		if !ok {
			return effectiveVisibility{}, false
		}
		if parent, ok = classEffectiveVisibility(ctx, o); !ok {
			return effectiveVisibility{}, false
		}
	} else {
		outer = 0
	}
	return ctx.evLowerBound(parent, toEffectiveVisibility(status.Visibility, outer, true)), true
}

// callableEffectiveVisibility is FirCallableSymbol.effectiveVisibility (false: status not resolved).
func callableEffectiveVisibility(ctx *Context, c sema.CallableSymbol) (effectiveVisibility, bool) {
	if calls.IsLocalSymbol(c) {
		return ev(evLocal), true
	}
	data := c.Data()
	status, ok := data.Status.Get()
	if !ok {
		return effectiveVisibility{}, false
	}
	parent := ev(evPublic)
	if dc := data.DispatchClass; dc != 0 {
		if dc.IsLocal() {
			parent = ev(evLocal)
		} else {
			k, ok := ctx.classLike(dc)
			if !ok {
				return effectiveVisibility{}, false
			}
			if parent, ok = classEffectiveVisibility(ctx, k); !ok {
				return effectiveVisibility{}, false
			}
		}
	}
	return ctx.evLowerBound(parent, toEffectiveVisibility(status.Visibility, data.DispatchClass, false)), true
}

// isMemberVisible is FirVisibilityChecker.isVisible(member, ..., dispatchReceiver = null) for a
// class member used from the checked position.
func isMemberVisible(ctx *Context, member sema.CallableSymbol) bool {
	owner := member.Data().DispatchClass
	var containing []sema.ClassId
	for _, c := range ctx.ContainingDeclarations {
		if c.Symbol.Kind == resolver.DeclClass {
			containing = append(containing, c.Symbol.Class.ClassId())
		}
	}
	switch resolver.CallableVisibility(ctx.R, member) {
	case sema.Public, sema.UnknownVisibility, sema.LocalVisibility:
		return true
	case sema.Internal:
		s, ok := member.Data().Origin.HasSession()
		if !ok {
			return false
		}
		if s == ctx.Session {
			return true
		}
		for _, f := range ctx.R.Session(ctx.Session).Friends {
			if f == s {
				return true
			}
		}
		return false
	case sema.Private, sema.PrivateToThis:
		if owner == 0 {
			o := member.Data().Origin
			return o.Kind == sema.OriginSource && o.File == ctx.File.Id
		}
		for _, c := range containing {
			for x, ok := c, true; ok; x, ok = x.Outer() {
				if x == owner {
					return true
				}
			}
		}
		return false
	}
	if owner == 0 {
		return true
	}
	star := func(id sema.ClassId) sema.TypeId {
		n := 0
		if s, ok := ctx.classLike(id); ok {
			n = len(s.Data().TypeParameters)
		}
		return sema.ClassType(id, make([]sema.Projection, n), false)
	}
	for _, c := range containing {
		if c == owner || isSubtypeOf(ctx, star(c), star(owner)) {
			return true
		}
	}
	return false
}
