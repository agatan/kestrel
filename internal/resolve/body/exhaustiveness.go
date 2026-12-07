package body

// Port of FirWhenExhaustivenessComputer.kt and collectAllSubclassesOfSealed of
// FirSealedSiblingsCalculator.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
// Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Go.
// Union (rich error) types and expect classes are not modeled; ImprovedExhaustivenessChecksIn23
// (subtyping-based sealed checks) is the only sealed branch processing.

import (
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type exhaustivenessChecker uint8

const (
	checkBoolean exhaustivenessChecker = iota
	checkEnum
	checkSealed
	checkNothing
	checkNullable
	checkSelfType
)

var unknownMissing = []hir.WhenMissingCase{{Kind: hir.MissingUnknown}}

// ComputeExhaustivenessStatus is FirWhenExhaustivenessComputer.computeExhaustivenessStatus.
func (b *Transformer) ComputeExhaustivenessStatus(id sema.ExprId) hir.ExhaustivenessStatus {
	hasElse := b.whenHasElseBranch(id)
	subjectType, ok := b.whenSubjectType(id)
	if !ok {
		if hasElse {
			return hir.ExhaustivenessStatus{Kind: hir.ProperlyExhaustive}
		}
		return hir.ExhaustivenessStatus{Kind: hir.NotExhaustive, Reasons: unknownMissing}
	}
	if hasElse {
		if b.exhaustivenessForType(id, subjectType.UpperBoundIfFlexible()).Kind == hir.ProperlyExhaustive {
			return hir.ExhaustivenessStatus{Kind: hir.RedundantlyExhaustive}
		}
		return hir.ExhaustivenessStatus{Kind: hir.ProperlyExhaustive}
	}
	return b.exhaustivenessForType(id, b.minimumBoundIfFlexible(subjectType))
}

func (b *Transformer) whenHasElseBranch(id sema.ExprId) bool {
	k, ok := b.Kind(id).(*hir.When)
	if !ok {
		return false
	}
	for _, br := range k.Branches {
		if _, isElse := b.Kind(br.Condition).(*hir.ElseIfTrue); isElse {
			return true
		}
	}
	return false
}

// whenSubjectType is getSubjectType.
func (b *Transformer) whenSubjectType(id sema.ExprId) (sema.TypeId, bool) {
	k, ok := b.Kind(id).(*hir.When)
	if !ok || k.SubjectVariable == 0 {
		return 0, false
	}
	v := k.SubjectVariable
	decl := b.Arena.Decl(v)
	p, ok := decl.Kind.(*hir.PropertyDecl)
	if !ok {
		return 0, false
	}
	isImplicitSubject := decl.Origin == hir.OriginImplicitWhenSubject
	hasExplicitType := !isImplicitTypeRef(b.Arena.TypeRef(p.ReturnType))
	useVariableType := !isImplicitSubject && (!b.Supports(ts.ImprovedExhaustivenessCheckForSubjectVariable24) || hasExplicitType)
	var t sema.TypeId
	if useVariableType {
		if s := b.LocalSymbol(v); s.Kind == LocalCallable {
			t = b.ReturnTypeOf(s.Callable)
		}
	}
	if t == 0 && p.Initializer != nil {
		t = b.Ty(p.Initializer.Root)
	}
	if t == 0 {
		return 0, false
	}
	return b.FullyExpandedType(t), true
}

// minimumBoundIfFlexible is minimumBoundIfFlexible.
func (b *Transformer) minimumBoundIfFlexible(t sema.TypeId) sema.TypeId {
	switch t.Kind() {
	case sema.KDynamic:
		if b.Supports(ts.ImprovedExhaustivenessChecksIn21) {
			return t.UpperBoundIfFlexible()
		}
		return t.LowerBoundIfFlexible()
	case sema.KFlexible:
		return t.LowerBoundIfFlexible()
	}
	return t
}

func (b *Transformer) whenIsEmpty(id sema.ExprId) bool {
	k, ok := b.Kind(id).(*hir.When)
	return ok && len(k.Branches) == 0
}

// exhaustivenessForType is computeExhaustivenessStatus(whenExpression, subjectType).
func (b *Transformer) exhaustivenessForType(id sema.ExprId, subjectType sema.TypeId) hir.ExhaustivenessStatus {
	approximated := b.ApproximateToSuperTypeFinalForExhaustiveness(subjectType)
	if b.whenIsEmpty(id) && ts.IsNothing(approximated) {
		return hir.ExhaustivenessStatus{Kind: hir.ExhaustiveAsNothing}
	}
	var status *hir.ExhaustivenessStatus
	for _, component := range b.unwrapTypeParameterAndIntersectionTypes(approximated) {
		local := b.statusForNonIntersectionType(id, component)
		if local.Kind == hir.ProperlyExhaustive {
			return local
		}
		if status == nil {
			status = &local
		}
	}
	if status != nil {
		return *status
	}
	return hir.ExhaustivenessStatus{Kind: hir.NotExhaustive, Reasons: unknownMissing, SubjectType: approximated}
}

// unwrapTypeParameterAndIntersectionTypes is unwrapTypeParameterAndIntersectionTypes.
func (b *Transformer) unwrapTypeParameterAndIntersectionTypes(t sema.TypeId) []sema.TypeId {
	improved := b.Supports(ts.ImprovedExhaustivenessChecksIn21)
	d := t.Value()
	switch {
	case d.Kind == sema.KIntersection:
		return append([]sema.TypeId(nil), d.Types()...)
	case d.Kind == sema.KTypeParameter && improved:
		var out []sema.TypeId
		bounds, _ := d.Param.Data().Bounds.Get()
		for _, bound := range bounds {
			out = append(out, b.unwrapTypeParameterAndIntersectionTypes(bound)...)
		}
		return append(out, t)
	case d.Kind == sema.KDefinitelyNotNull && improved:
		inner := b.unwrapTypeParameterAndIntersectionTypes(d.Original())
		for i, x := range inner {
			inner[i] = b.TC.MakeDefinitelyNotNullOrNotNull(x, false)
		}
		return inner
	}
	return []sema.TypeId{t}
}

func (b *Transformer) regularClassOf(t sema.TypeId) (sema.ClassSymbol, bool) {
	c := t.LowerBoundIfFlexible()
	if c.Kind() == sema.KDefinitelyNotNull {
		c = c.Data().Original()
	}
	id := c.ClassId()
	if id == 0 {
		return 0, false
	}
	sym, ok := b.R.ClassLike(b.Session, id)
	if !ok || sym.Data().Like.Tag != sema.LikeClass {
		return 0, false
	}
	return sym, true
}

// checkersFor is getCheckers.
func (b *Transformer) checkersFor(t sema.TypeId) []exhaustivenessChecker {
	var out []exhaustivenessChecker
	if t.ClassId() == sema.StandardClassIDs().Boolean && t.ClassId() != 0 {
		out = append(out, checkBoolean)
	}
	if c, ok := b.regularClassOf(t); ok {
		if c.Data().Like.Class == sema.KindEnumClass {
			out = append(out, checkEnum)
		}
		if b.R.Modality(c) == sema.Sealed {
			out = append(out, checkSealed)
		}
	}
	if ts.IsNothing(t) || ts.IsNullableNothing(t) {
		out = append(out, checkNothing)
	}
	if len(out) > 0 && t.IsMarkedNullable() {
		out = append(out, checkNullable)
	}
	if len(out) == 0 {
		out = append(out, checkSelfType)
	}
	return out
}

// statusForNonIntersectionType is computeStatusForNonIntersectionType.
func (b *Transformer) statusForNonIntersectionType(id sema.ExprId, t sema.TypeId) hir.ExhaustivenessStatus {
	var missing []hir.WhenMissingCase
	for _, c := range b.checkersFor(t) {
		missing = b.computeMissingCases(c, id, t, missing)
	}
	if len(missing) == 0 && b.whenIsEmpty(id) {
		missing = append(missing, hir.WhenMissingCase{Kind: hir.MissingUnknown})
	}
	if len(missing) == 0 {
		return hir.ExhaustivenessStatus{Kind: hir.ProperlyExhaustive}
	}
	return hir.ExhaustivenessStatus{Kind: hir.NotExhaustive, Reasons: missing, SubjectType: t}
}

// exhaustivenessConditions are the conditions that participate in exhaustiveness
// (AbstractConditionChecker): branch conditions without guards, through ||.
func (b *Transformer) exhaustivenessConditions(id sema.ExprId) []sema.ExprId {
	k, ok := b.Kind(id).(*hir.When)
	if !ok {
		return nil
	}
	var out, stack []sema.ExprId
	for i := len(k.Branches) - 1; i >= 0; i-- {
		if !k.Branches[i].HasGuard {
			stack = append(stack, k.Branches[i].Condition)
		}
	}
	for len(stack) > 0 {
		c := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if op, ok := b.Kind(c).(*hir.BooleanOperator); ok && !op.IsAnd {
			stack = append(stack, op.Right, op.Left)
			continue
		}
		out = append(out, c)
	}
	return out
}

// subjectLowerTypes is (whenExpression.subjectVariable?.initializer as?
// FirSmartCastExpression)?.lowerTypesFromSmartCast with DataFlowBasedExhaustiveness: values the
// subject is known not to be.
func (b *Transformer) subjectLowerTypes(id sema.ExprId) []hir.SmartcastLowerType {
	if !b.Supports(ts.DataFlowBasedExhaustiveness) {
		return nil
	}
	k, ok := b.Kind(id).(*hir.When)
	if !ok || k.SubjectVariable == 0 {
		return nil
	}
	p, ok := b.Arena.Decl(k.SubjectVariable).Kind.(*hir.PropertyDecl)
	if !ok || p.Initializer == nil {
		return nil
	}
	if sc, ok := b.Kind(p.Initializer.Root).(*hir.SmartCast); ok {
		return sc.LowerTypes
	}
	return nil
}

func isEqOrIdentity(op hir.EqualityOperator) bool { return op == hir.OpEq || op == hir.OpIdentity }

func (b *Transformer) computeMissingCases(checker exhaustivenessChecker, id sema.ExprId, t sema.TypeId, out []hir.WhenMissingCase) []hir.WhenMissingCase {
	conditions := b.exhaustivenessConditions(id)
	knownNonValues := b.subjectLowerTypes(id)
	switch checker {
	case checkNullable:
		if b.isNullBranchMissing(conditions) {
			out = append(out, hir.WhenMissingCase{Kind: hir.MissingNull})
		}
	case checkBoolean:
		if b.Supports(ts.ImprovedExhaustivenessChecksIn21) && b.isExhaustiveThroughSelfTypeCheck(conditions, t) {
			return out
		}
		hasTrue, hasFalse := false, false
		for _, l := range knownNonValues {
			if l.Kind == hir.LowerBooleanLiteral {
				if l.Bool {
					hasTrue = true
				} else {
					hasFalse = true
				}
			}
		}
		for _, c := range conditions {
			if eq, ok := b.Kind(c).(*hir.Equality); ok && isEqOrIdentity(eq.Op) {
				if lit, ok := b.Kind(eq.Right).(*hir.Literal); ok && lit.Value.Kind == hir.ValBool {
					if lit.Value.I != 0 {
						hasTrue = true
					} else {
						hasFalse = true
					}
				}
			}
		}
		if !hasTrue {
			out = append(out, hir.WhenMissingCase{Kind: hir.MissingBoolean, Bool: true})
		}
		if !hasFalse {
			out = append(out, hir.WhenMissingCase{Kind: hir.MissingBoolean, Bool: false})
		}
	case checkEnum:
		if b.isExhaustiveThroughSelfTypeCheck(conditions, t) {
			return out
		}
		class, ok := b.regularClassOf(t)
		if !ok {
			return out
		}
		var notChecked []sema.CallableSymbol
		if m, ok := firjava.ClassMembers(class); ok {
			for _, e := range m.EnumEntries {
				known := false
				for _, l := range knownNonValues {
					if l.Kind == hir.LowerSymbol && l.Symbol.Kind == hir.SymCallable && l.Symbol.Callable == e {
						known = true
						break
					}
				}
				if !known {
					notChecked = append(notChecked, e)
				}
			}
		}
		for _, c := range conditions {
			eq, ok := b.Kind(c).(*hir.Equality)
			if !ok || !isEqOrIdentity(eq.Op) {
				continue
			}
			right := b.UnwrapSmartcastExpression(eq.Right)
			if ref := b.CalleeOf(right); ref != nil && ref.Kind == hir.RefResolvedNamed && ref.ResolvedSymbol.Kind == hir.SymCallable {
				if s := ref.ResolvedSymbol.Callable; s.Kind() == sema.CallableEnumEntry {
					notChecked = slices.DeleteFunc(notChecked, func(e sema.CallableSymbol) bool { return e == s })
				}
			}
		}
		for _, e := range notChecked {
			out = append(out, hir.WhenMissingCase{Kind: hir.MissingEnumCheck, Callable: e.Data().Id})
		}
	case checkSealed:
		class, ok := b.regularClassOf(t)
		if !ok {
			return out
		}
		all := b.collectAllSubclassesIfSealed(class)
		type branch struct {
			symbol  sema.ClassSymbol
			negated bool
		}
		var branches []branch
		// inferVariantsFromSubjectSmartCast: known non-types of the subject count as checked
		// branches.
		for _, l := range knownNonValues {
			switch {
			case l.Kind == hir.LowerCone:
				if c := b.FullyExpandedType(l.Type).ClassId(); c != 0 {
					if s, ok := b.R.ClassLike(b.Session, c); ok {
						branches = append(branches, branch{s, false})
					}
				}
			case l.Kind == hir.LowerSymbol && l.Symbol.Kind == hir.SymClass:
				branches = append(branches, branch{l.Symbol.Class, false})
			}
		}
		for _, c := range conditions {
			switch k := b.Kind(c).(type) {
			case *hir.Equality:
				negated := k.Op == hir.OpNotEq || k.Op == hir.OpNotIdentity
				right := b.UnwrapSmartcastExpression(k.Right)
				if q, ok := b.Kind(right).(*hir.ResolvedQualifierExpr); ok && q.Q.AccessedObject != 0 {
					branches = append(branches, branch{q.Q.AccessedObject, negated})
				}
			case *hir.TypeOperatorCall:
				if k.Op != hir.OpIs && k.Op != hir.OpNotIs {
					continue
				}
				ct := b.Arena.TypeRef(k.TypeRef).Ty
				if ct == 0 {
					continue
				}
				id := b.FullyExpandedType(ct).ClassId()
				if id == 0 {
					continue
				}
				if s, ok := b.R.ClassLike(b.Session, id); ok {
					branches = append(branches, branch{s, k.Op == hir.OpNotIs})
				}
			}
		}
		checked := map[sema.ClassSymbol]struct{}{}
		for _, br := range branches {
			for _, sub := range all {
				isSub := b.isSubclassOf(sub, br.symbol)
				hit := isSub
				if br.negated {
					hit = !isSub && !b.isSubclassOf(br.symbol, sub)
				}
				if hit {
					checked[sub] = struct{}{}
				}
			}
		}
		for _, sub := range all {
			if _, ok := checked[sub]; ok {
				continue
			}
			like := sub.Data().Like
			if like.Tag == sema.LikeClass && like.Class == sema.KindEnumClass {
				out = b.computeMissingCases(checkEnum, id, memberscope.DefaultType(sub), out)
				continue
			}
			isSingleton := like.Tag == sema.LikeClass && (like.Class == sema.KindObject || like.Class == sema.KindEnumEntry)
			out = append(out, hir.WhenMissingCase{Kind: hir.MissingIsTypeCheck, ClassId: sub.ClassId(), IsSingleton: isSingleton, NumTypeArgs: uint32(b.R.OwnTypeParameterCount(sub))})
		}
	case checkSelfType:
		if !b.isExhaustiveThroughSelfTypeCheck(conditions, t) {
			out = append(out, hir.WhenMissingCase{Kind: hir.MissingUnknown})
		}
	}
	return out
}

func (b *Transformer) isNullBranchMissing(conditions []sema.ExprId) bool {
	for _, c := range conditions {
		switch k := b.Kind(c).(type) {
		case *hir.Equality:
			if t := b.Ty(k.Right); t != 0 && ts.IsNullableNothing(t) {
				return false
			}
		case *hir.TypeOperatorCall:
			if k.Op == hir.OpIs {
				if t := b.Arena.TypeRef(k.TypeRef).Ty; t != 0 && ts.IsMarkedOrFlexiblyNullable(t) {
					return false
				}
			}
		}
	}
	return true
}

// isExhaustiveThroughSelfTypeCheck is WhenSelfTypeExhaustivenessChecker.isExhaustiveThroughSelfTypeCheck.
func (b *Transformer) isExhaustiveThroughSelfTypeCheck(conditions []sema.ExprId, t sema.TypeId) bool {
	if ts.IsMarkedOrFlexiblyNullable(t) && b.isNullBranchMissing(conditions) {
		return false
	}
	converted := b.TC.WithNullability(t, false)
	dataFlow := b.Supports(ts.DataFlowBasedExhaustiveness)
	for _, c := range conditions {
		var ct sema.TypeId
		switch k := b.Kind(c).(type) {
		case *hir.TypeOperatorCall:
			if k.Op == hir.OpIs {
				ct = b.Arena.TypeRef(k.TypeRef).Ty
			}
		case *hir.Equality:
			if dataFlow && isEqOrIdentity(k.Op) {
				if q, ok := b.Kind(k.Right).(*hir.ResolvedQualifierExpr); ok && q.Q.Symbol != 0 {
					if like := q.Q.Symbol.Data().Like; like.Tag == sema.LikeClass && like.Class == sema.KindObject {
						ct = b.Ty(k.Right)
					}
				}
			}
		}
		// isSubtypeOf(it, session): error types are not equal to anything.
		if ct != 0 && b.TC.IsSubtypeOfTypes(converted, ct, false) {
			return true
		}
	}
	return false
}

// collectAllSubclassesIfSealed is collectAllSubclassesIfSealed: the non-sealed leaves of a sealed
// hierarchy.
func (b *Transformer) collectAllSubclassesIfSealed(class sema.ClassSymbol) []sema.ClassSymbol {
	var out []sema.ClassSymbol
	visited := map[sema.ClassSymbol]struct{}{class: {}}
	b.collectSubclasses(class, visited, &out)
	return out
}

func (b *Transformer) collectSubclasses(class sema.ClassSymbol, visited map[sema.ClassSymbol]struct{}, out *[]sema.ClassSymbol) {
	if class.Data().Like.Tag != sema.LikeClass || b.R.Modality(class) != sema.Sealed {
		if !slices.Contains(*out, class) {
			*out = append(*out, class)
		}
		return
	}
	// A sealed Java class that is not abstract is a case of its own.
	if info := firjava.JavaClassInfo(class); info != nil && info.IsNonAbstractSealed && !slices.Contains(*out, class) {
		*out = append(*out, class)
	}
	inheritors, _ := class.Data().SealedInheritors.Get()
	for _, id := range inheritors {
		inheritor, ok := b.R.ClassLike(b.Session, id)
		if !ok {
			continue
		}
		if _, seen := visited[inheritor]; seen {
			continue
		}
		visited[inheritor] = struct{}{}
		b.collectSubclasses(inheritor, visited, out)
	}
}

// isSubclassOf is isSubclassOf(other, isStrict = false, lookupInterfaces = true).
func (b *Transformer) isSubclassOf(sub, sup sema.ClassSymbol) bool {
	if sub == sup {
		return true
	}
	stack := []sema.ClassSymbol{sub}
	visited := map[sema.ClassSymbol]struct{}{}
	for len(stack) > 0 {
		c := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		if _, seen := visited[c]; seen {
			continue
		}
		visited[c] = struct{}{}
		for _, st := range b.R.Supertypes(c) {
			id := b.FullyExpandedType(st).ClassId()
			if id == 0 {
				continue
			}
			s, ok := b.R.ClassLike(b.Session, id)
			if !ok {
				continue
			}
			if s == sup {
				return true
			}
			stack = append(stack, s)
		}
	}
	return false
}
