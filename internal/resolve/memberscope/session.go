package memberscope

// Port of ScopeSession.kt and of the session-level scope caches (FirDeclaredMemberScopeProvider,
// FirIntersectionOverrideStorage, FirSubstitutionOverrideStorage, FirSynthesizedStorage) via
// scopes/member/session.rs. One ScopeSession per use-site session, shared by all files and
// goroutines of that session; upstream keys scopes by (useSiteSession, symbol), the session
// part is implicit here.

import (
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

// SubstitutionScopeKey is ConeSubstitutionScopeKey (DefaultConeSubstitutionScopeKey + the class
// the scope is for).
type SubstitutionScopeKey struct {
	// Class is the class whose unsubstituted scope is substituted.
	Class sema.ClassSymbol
	// DispatchReceiverClass is lookupTag (classFirDispatchReceiver).
	DispatchReceiverClass sema.ClassId
	IsFromExpectClass     bool
	Substitutor           *Substitutor
	// DerivedClass is derivedClassLookupTag (memberOwnerLookupTag).
	DerivedClass sema.ClassId
}

type classAndName struct {
	class sema.ClassSymbol
	name  sema.Name
}

type scopeAndCalculator struct {
	scope TypeScope
	calc  CallableCopyTypeCalculator
}

// ScopeSession is ScopeSession plus the scope storages of the use-site session.
type ScopeSession struct {
	Env Env
	// ClassSummaries are summaries of a class's members other packages memoize per session
	// (keyed by the class symbol; the checkers' inherited abstract names).
	ClassSummaries sync.Map
	// OverrideChecker is session.firOverrideChecker.
	OverrideChecker *StandardOverrideChecker
	// IntersectionOverrideChecker is FirIntersectionScopeOverrideChecker(session).
	IntersectionOverrideChecker *IntersectionScopeOverrideChecker

	useSite       shardedMap[sema.ClassSymbol, TypeScope]
	declared      shardedMap[sema.ClassSymbol, *ClassDeclaredMemberScope]
	nested        shardedMap[sema.ClassSymbol, *NestedClassifierScope]
	statics       shardedMap[sema.ClassSymbol, NamesAwareScope]
	substitution  shardedMap[SubstitutionScopeKey, TypeScope]
	typeParameter shardedMap[sema.TypeParamId, TypeScope]
	// intersectionType are the scopes of intersection types (not cached upstream; cached here
	// so that intersection scopes and their results are created once).
	intersectionType shardedMap[sema.TypeId, TypeScope]
	// intersectionOverrides is FirIntersectionOverrideStorage: (dispatch receiver type, key
	// symbol) -> override.
	intersectionOverrides shardedMap[typeAndSymbol, MemberWithBaseScope]
	// synthesized is FirSynthesizedStorage: (class, name) -> synthesized equals/hashCode/toString.
	synthesized shardedMap[classAndName, sema.CallableSymbol]
	// classType is scope(type) of class-like types whose substitution has no captured types
	// (nil: no scope).
	classType shardedMap[sema.TypeId, TypeScope]
	// updaters are the FirScopeWithCallableCopyReturnTypeUpdater wrappers.
	updaters shardedMap[scopeAndCalculator, TypeScope]
	// sams are resolveFunctionTypeIfSamInterface by class.
	sams shardedMap[sema.ClassSymbol, samResult]
	// java holds the scopes of the Java facade (JavaScopeProvider).
	java javaScopeCaches
	// dynamicFunctions and dynamicProperties are FirDynamicMembersStorage's caches by name.
	dynamicFunctions, dynamicProperties shardedMap[sema.Name, sema.CallableSymbol]
}

// NewScopeSession creates the scope session of a use-site session; it lives as long as the
// scopes it caches.
func NewScopeSession(env Env) *ScopeSession {
	standard := &StandardOverrideChecker{env: env}
	return &ScopeSession{
		Env:                         env,
		OverrideChecker:             standard,
		IntersectionOverrideChecker: &IntersectionScopeOverrideChecker{env: env, standard: standard, jvmRules: NewJavaOverridabilityRules(env)},
	}
}
