package memberscope

// Port of Visibilities.kt (compare, isPrivate), JavaVisibilities.kt (compareTo, normalize) and
// FirVisibilityChecker.isVisibleForOverriding via scopes/member/visibility.rs.

import "github.com/agatan/kestrel/internal/sema"

func isPrivate(v sema.Visibility) bool { return v == sema.Private || v == sema.PrivateToThis }

// compareLocal is Visibilities.compareLocal (ok false: incomparable).
func compareLocal(first, second sema.Visibility) (int, bool) {
	if first == second {
		return 0, true
	}
	index := func(v sema.Visibility) int {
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
	a, b := index(first), index(second)
	if a < 0 || b < 0 || a == b {
		return 0, false
	}
	return a - b, true
}

// compareTo is Visibility.compareTo (with the Java overrides).
func compareTo(this, other sema.Visibility) (int, bool) {
	switch this {
	case sema.PackagePrivate:
		switch {
		case this == other:
			return 0, true
		case isPrivate(other):
			return 1, true
		}
		return -1, true
	case sema.ProtectedAndPackage:
		switch {
		case this == other:
			return 0, true
		case other == sema.Internal:
			return 0, false
		case isPrivate(other):
			return 1, true
		}
		return -1, true
	}
	return compareLocal(this, other)
}

// CompareVisibilities is Visibilities.compare.
func CompareVisibilities(first, second sema.Visibility) (int, bool) {
	if r, ok := compareTo(first, second); ok {
		return r, true
	}
	r, ok := compareTo(second, first)
	return -r, ok
}

// NormalizeVisibility is Visibility.normalize().
func NormalizeVisibility(v sema.Visibility) sema.Visibility {
	if v == sema.PackagePrivate || v == sema.ProtectedAndPackage {
		return sema.Protected
	}
	return v
}

// IsVisibleForOverriding is FirVisibilityChecker.isVisibleForOverriding(derivedClassModuleData,
// packageOfDerivedClass, candidateInBaseClass).
func IsVisibleForOverriding(env Env, derivedModule ModuleKey, derivedPackage sema.FqName, candidateInBaseClass sema.CallableSymbol) bool {
	// It is important for package-private visibility as fake override can be in another package.
	c := OriginalOrSelf(candidateInBaseClass)
	switch Status(c).Visibility {
	case sema.Internal:
		m := ModuleKeyOf(c.Data().Origin)
		return m == derivedModule || env.IsFriendModule(m)
	case sema.Private, sema.PrivateToThis:
		return false
	case sema.Protected:
		return true
	case sema.PackagePrivate:
		// JvmVisibilityChecker.platformOverrideVisibilityCheck.
		return c.Data().Id.Package == derivedPackage
	}
	return true
}
