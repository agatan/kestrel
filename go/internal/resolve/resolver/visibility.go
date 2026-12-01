package resolver

// Port of visibility.rs: the visibility checks of the header phases (FirVisibilityChecker for
// classifiers referenced in types, FirImportsChecker.isVisible).

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
)

// CallableVisibility is the declared or resolved visibility of a callable.
func CallableVisibility(r *Resolver, c sema.CallableSymbol) sema.Visibility {
	d := c.Data()
	if st, ok := d.Status.Get(); ok {
		return st.Visibility
	}
	if d.Origin.Kind == sema.OriginSource {
		m := r.HirFile(d.Origin.File).Arena.Decl(d.Origin.Decl).Modifiers
		switch {
		case m.Has(hir.ModPrivate):
			return sema.Private
		case m.Has(hir.ModProtected):
			return sema.Protected
		case m.Has(hir.ModInternal):
			return sema.Internal
		}
	}
	return sema.Public
}

func declarationFile(o sema.Origin) (sema.FileId, bool) {
	if o.Kind == sema.OriginSource || o.Kind == sema.OriginLocal {
		return o.File, true
	}
	return 0, false
}

func inFile(o sema.Origin, file sema.FileId) bool {
	f, ok := declarationFile(o)
	return ok && f == file
}

// internalVisible: internal means the same module or a friend module (isInFriendModule).
func internalVisible(r *Resolver, useSession sema.SessionId, o sema.Origin) bool {
	if o.Kind == sema.OriginLibrary || o.Kind == sema.OriginJava {
		for _, root := range r.Session(useSession).Providers.FriendRoots {
			if root == o.Root {
				return true
			}
		}
		return false
	}
	s, ok := o.HasSession()
	if !ok {
		return false
	}
	if s == useSession {
		return true
	}
	for _, f := range r.Session(useSession).Friends {
		if f == s {
			return true
		}
	}
	return false
}

// IsClassVisible is FirVisibilityChecker.isVisible for a classifier referenced from useFile
// inside containing classes (outermost first).
func IsClassVisible(r *Resolver, useSession sema.SessionId, useFile sema.FileId, containing []sema.ClassSymbol, target sema.ClassSymbol) bool {
	if !isSpecificClassVisible(r, useSession, useFile, containing, target) {
		return false
	}
	// isVisible: every containing class too (parentDeclarationSequence), e.g. the nested class
	// of a private class of another file.
	id := target.ClassId()
	if id.IsLocal() {
		return true
	}
	for outer, ok := id.Outer(); ok; outer, ok = outer.Outer() {
		c, found := r.ClassLike(useSession, outer)
		if !found {
			return true
		}
		if !isSpecificClassVisible(r, useSession, useFile, containing, c) {
			return false
		}
	}
	return true
}

// isSpecificClassVisible is isSpecificDeclarationVisible of a class-like declaration.
func isSpecificClassVisible(r *Resolver, useSession sema.SessionId, useFile sema.FileId, containing []sema.ClassSymbol, target sema.ClassSymbol) bool {
	d := target.Data()
	usePackage := func() sema.FqName { return r.HirFile(useFile).Package }
	switch r.ClassStatus(target).Visibility {
	case sema.Public, sema.UnknownVisibility, sema.LocalVisibility:
		return true
	case sema.Internal:
		return internalVisible(r, useSession, d.Origin)
	case sema.Private, sema.PrivateToThis:
		outer, ok := d.ClassId.Outer()
		if !ok {
			return inFile(d.Origin, useFile)
		}
		owner := outer
		if c, ok := r.ClassLike(useSession, outer); ok && r.IsCompanion(c) {
			if o2, ok := outer.Outer(); ok {
				owner = o2
			}
		}
		for _, c := range containing {
			if c.ClassId() == owner || c.ClassId() == outer {
				return true
			}
		}
		return false
	case sema.Protected:
		outer, ok := d.ClassId.Outer()
		if !ok {
			return true
		}
		for _, c := range containing {
			if isSubclassOf(r, useSession, c, outer) {
				return true
			}
		}
		return false
	case sema.PackagePrivate:
		return d.ClassId.Package() == usePackage()
	case sema.ProtectedAndPackage:
		if d.ClassId.Package() == usePackage() {
			return true
		}
		outer, ok := d.ClassId.Outer()
		if !ok {
			return true
		}
		for _, c := range containing {
			if isSubclassOf(r, useSession, c, outer) {
				return true
			}
		}
		return false
	}
	return true
}

// isSubclassOf: c is owner or a subclass of it. A class whose supertypes are not computed yet
// counts as having none (SupertypeComputationSession.supertypesSupplier; R84).
func isSubclassOf(r *Resolver, session sema.SessionId, c sema.ClassSymbol, owner sema.ClassId) bool {
	stack := []sema.ClassSymbol{c}
	var visited []sema.ClassSymbol
	for len(stack) > 0 {
		cur := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if cur.ClassId() == owner {
			return true
		}
		seen := false
		for _, v := range visited {
			if v == cur {
				seen = true
				break
			}
		}
		if seen {
			continue
		}
		visited = append(visited, cur)
		sts, ok := r.PublishedSupertypes(cur)
		if !ok {
			// SupertypeComputationSession.supertypesSupplier: a class whose supertypes are not
			// computed yet (e.g. the class whose supertypes are being resolved) has none.
			continue
		}
		for _, st := range sts {
			if st.Kind() == sema.KClass {
				if s, ok := r.ClassLike(session, st.ClassId()); ok {
					stack = append(stack, s)
				}
			}
		}
	}
	return false
}

// IsClassVisibleInImport is FirImportsChecker.isVisible for classifiers.
func IsClassVisibleInImport(r *Resolver, useSession sema.SessionId, useFile sema.FileId, target sema.ClassSymbol) bool {
	d := target.Data()
	switch r.ClassStatus(target).Visibility {
	case sema.Private, sema.PrivateToThis, sema.LocalVisibility:
		return inFile(d.Origin, useFile)
	case sema.Internal:
		return internalVisible(r, useSession, d.Origin)
	case sema.PackagePrivate:
		return d.ClassId.Package() == r.HirFile(useFile).Package
	}
	return true
}

// IsCallableVisibleInImport is FirImportsChecker.isVisible for callables.
func IsCallableVisibleInImport(r *Resolver, useSession sema.SessionId, useFile sema.FileId, target sema.CallableSymbol) bool {
	d := target.Data()
	switch CallableVisibility(r, target) {
	case sema.Private, sema.PrivateToThis, sema.LocalVisibility:
		return inFile(d.Origin, useFile)
	case sema.Internal:
		return internalVisible(r, useSession, d.Origin)
	case sema.PackagePrivate:
		return d.Id.Package == r.HirFile(useFile).Package
	}
	return true
}
