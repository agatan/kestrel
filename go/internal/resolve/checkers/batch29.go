package checkers

// Port of crates/ktrs_resolve/src/checkers/declaration/not_implemented (kotlinc 2.4.21
// FirNotImplementedOverrideChecker).

import (
	"slices"
	"strings"

	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/memberscope"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

type implStatus uint8

const (
	implNotImplemented implStatus = iota
	implAmbiguouslyInherited
	implOther
)

func lookupClassOf(ctx *Context, c sema.CallableSymbol) sema.ClassSymbol {
	id := memberscope.ContainingClassLookupTag(c)
	if id == 0 {
		return 0
	}
	k, _ := ctx.classLike(id)
	return k
}

func classKindIs(ctx *Context, c sema.ClassSymbol, kinds ...sema.ClassKind) bool {
	if c == 0 {
		return false
	}
	k, ok := ctx.R.ClassKind(c)
	return ok && slices.Contains(kinds, k)
}

// subjectToManyNotImplemented is subjectToManyNotImplemented.
func subjectToManyNotImplemented(ctx *Context, symbols []sema.CallableSymbol) bool {
	classImpl, ifaceImpl, ifaceAbstract := 0, 0, 0
	for _, s := range symbols {
		iface := classKindIs(ctx, lookupClassOf(ctx, s), sema.KindInterface)
		if ovStatus(s).Modality != sema.Abstract {
			if iface {
				ifaceImpl++
			} else {
				classImpl++
			}
		} else if iface {
			ifaceAbstract++
		}
		if classImpl+ifaceImpl > 1 || (ifaceImpl > 0 && ifaceAbstract > 0) {
			return true
		}
	}
	return false
}

// implementationStatus is getImplementationStatus.
func implementationStatus(ctx *Context, s sema.CallableSymbol, class sema.ClassSymbol, scope memberscope.TypeScope, env memberscope.Env) implStatus {
	containing := lookupClassOf(ctx, s)
	if memberscope.MultipleDelegatesWithTheSameSignature(s) && containing == class {
		return implAmbiguouslyInherited
	}
	if memberscope.IsIntersectionOverride(s) {
		member := memberscope.MemberWithBaseScope{Member: s, BaseScope: scope}
		nonSubsumed := memberscope.GetNonSubsumedOverriddenSymbols(member)
		trivial := memberscope.IsTrivialIntersection(member)
		if containing == class && !trivial && subjectToManyNotImplemented(ctx, nonSubsumed) {
			return implAmbiguouslyInherited
		}
		abstractFromClass, interfaceDelegation := false, false
		for _, i := range nonSubsumed {
			fromClass := classKindIs(ctx, lookupClassOf(ctx, memberscope.UnwrapFakeOverrides(i)), sema.KindClass)
			if ovStatus(i).Modality == sema.Abstract {
				abstractFromClass = abstractFromClass || fromClass
			} else if memberscope.IsDelegated(i) {
				interfaceDelegation = true
			}
		}
		if abstractFromClass && !interfaceDelegation {
			return implNotImplemented
		}
	}
	if s.Kind() == sema.CallableFunction && ctx.R.ClassStatus(class).Has(sema.StatusData) && memberscope.IsMethodOfAny(env, s) {
		return implOther
	}
	switch m := ovStatus(s).Modality; {
	case m == sema.Final:
		return implOther
	case containing == class && s.Data().Origin.IsSource():
		return implOther
	case m == sema.Abstract:
		return implNotImplemented
	}
	return implOther
}

func renderMembersPrefixed(ctx *Context, v []sema.CallableSymbol, unwrap bool) string {
	var b strings.Builder
	if len(v) == 1 {
		b.WriteString("member:")
	} else {
		b.WriteString("members:")
	}
	for _, s := range v {
		if unwrap {
			s = memberscope.UnwrapFakeOverrides(s)
		}
		b.WriteByte('\n')
		b.WriteString(resolver.RenderCallableSymbol(ctx.R, ctx.Session, s))
	}
	return b.String()
}

// notImplementedOverrideChecker is FirNotImplementedOverrideChecker.
func notImplementedOverrideChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	source := d.Decl.Source
	if source.Src.IsNone() || !(source.IsReal() || source.IsDesugared(sema.DEnumInitializer)) {
		return
	}
	if k.ClassKind == sema.KindAnnotationClass || k.ClassKind == sema.KindEnumClass {
		return
	}
	class, ok := d.Class()
	if !ok {
		return
	}
	phase := ctx.Bodies.Phase()
	if phase == nil {
		return
	}
	status := ctx.R.ClassStatus(class)
	if status.Has(sema.StatusExpect) {
		return
	}
	canHaveAbstract := status.Modality == sema.Abstract || status.Modality == sema.Sealed || (k.ClassKind == sema.KindInterface && status.Modality == sema.Open)
	if classReachesItself(ctx, class) {
		return
	}
	ss := phase.ScopeSession(ctx.Session)
	scope := ss.UnsubstitutedScope(class)
	var notImplemented, invisible, ambiguous, manyDelegates, incorrectlyDelegated []sema.CallableSymbol
	var selfDelegated []sema.ClassId
	allDelegatesAreSelf := false
	if k.ClassKind == sema.KindObject && len(k.DelegateFields) > 0 {
		supertypes, _ := class.Data().Supertypes.Get()
		for _, df := range k.DelegateFields {
			f, ok := d.Arena.Decl(df.Field).Kind.(*hir.FieldDecl)
			if !ok {
				continue
			}
			root, ok := codeRoot(ctx, d.Arena, f.Initializer)
			if !ok || root.Expr.Ty == 0 || fullyExpanded(ctx, root.Expr.Ty).ClassId() != class.ClassId() {
				continue
			}
			if int(df.Index) < len(supertypes) {
				if id := fullyExpanded(ctx, supertypes[df.Index]).ClassId(); id != 0 {
					selfDelegated = append(selfDelegated, id)
				}
			}
		}
		allDelegatesAreSelf = len(selfDelegated) == len(k.DelegateFields)
	}
	for _, name := range ctx.sortedCallableNames(scope) {
		memberscope.ProcessCallablesByNameOnce(scope, name, func(s sema.CallableSymbol) {
			if memberscope.IsDelegated(s) && !memberscope.IsIntersectionOverride(s) {
				if memberscope.MultipleDelegatesWithTheSameSignature(s) {
					manyDelegates = append(manyDelegates, s)
				}
				var owners []sema.ClassId
				if w := s.Data().Original; w != 0 {
					owners = append(owners, w.Data().DispatchClass)
				}
				owners = append(owners, memberscope.OriginalOrSelf(s).Data().DispatchClass)
				hit := allDelegatesAreSelf
				for _, o := range owners {
					hit = hit || (o != 0 && slices.Contains(selfDelegated, o))
				}
				if hit {
					incorrectlyDelegated = append(incorrectlyDelegated, s)
				}
				return
			}
			switch implementationStatus(ctx, s, class, scope, ss.Env) {
			case implNotImplemented:
				if isVisibleInClass(ctx, class, s) {
					notImplemented = append(notImplemented, s)
				} else {
					invisible = append(invisible, s)
				}
			case implAmbiguouslyInherited:
				ambiguous = append(ambiguous, s)
			}
		})
	}
	className := resolver.ClassOrObjectQuoted(class)
	if !canHaveAbstract {
		var iface, other []sema.CallableSymbol
		for _, s := range notImplemented {
			if classKindIs(ctx, lookupClassOf(ctx, memberscope.UnwrapFakeOverrides(s)), sema.KindInterface, sema.KindEnumClass) {
				iface = append(iface, s)
			} else {
				other = append(other, s)
			}
		}
		n := len(ctx.ContainingDeclarations)
		var containing *Containing
		if n > 0 {
			containing = &ctx.ContainingDeclarations[n-1]
		}
		isEnumEntryInitializer := false
		if containing != nil {
			_, isEntry := containing.Decl.Kind.(*hir.EnumEntryDecl)
			isEnumEntryInitializer = isEntry && source.IsDesugared(sema.DEnumInitializer)
		}
		if isEnumEntryInitializer && len(iface) > 0 {
			enumClass := ""
			for i := n - 2; i >= 0; i-- {
				if s := ctx.ContainingDeclarations[i].Symbol; s.Kind == resolver.DeclClass {
					enumClass = s.Class.ClassId().ShortName().String()
					break
				}
			}
			entryName := containing.Decl.Name.String()
			entry := "Enum entry '" + entryName + "'"
			if enumClass != "" {
				entry = "Enum entry '" + enumClass + "." + entryName + "'"
			}
			r.Report(source, "ABSTRACT_MEMBER_NOT_IMPLEMENTED_BY_ENUM_ENTRY", entry, renderMembersPrefixed(ctx, iface, true))
		} else if len(iface) > 0 {
			r.Report(source, "ABSTRACT_MEMBER_NOT_IMPLEMENTED", className, renderMembersPrefixed(ctx, iface, true))
		}
		if len(other) > 0 {
			r.Report(source, "ABSTRACT_CLASS_MEMBER_NOT_IMPLEMENTED", className, renderMembersPrefixed(ctx, other, true))
		}
		if len(incorrectlyDelegated) > 0 {
			r.ReportDeprecation(source, "ABSTRACT_MEMBER_INCORRECTLY_DELEGATED", ctx.Language(), className, renderMembersPrefixed(ctx, incorrectlyDelegated, true))
		}
		if len(invisible) > 0 {
			r.Report(source, "INVISIBLE_ABSTRACT_MEMBER_FROM_SUPER_ERROR", class.ClassId().ShortName().String(), renderMembersPrefixed(ctx, invisible, false))
		}
	}
	for _, s := range manyDelegates {
		r.Report(source, "MANY_IMPL_MEMBER_NOT_IMPLEMENTED", className, s.Name().String())
	}
	if len(manyDelegates) > 0 {
		return
	}
	for _, s := range ambiguous {
		var abstractOnes, implOnes []sema.CallableSymbol
		for _, i := range memberscope.GetNonSubsumedOverriddenSymbols(memberscope.MemberWithBaseScope{Member: s, BaseScope: scope}) {
			if ovStatus(i).Modality == sema.Abstract {
				abstractOnes = append(abstractOnes, i)
			} else {
				implOnes = append(implOnes, i)
			}
		}
		fromClass := func(v []sema.CallableSymbol) bool {
			return slices.ContainsFunc(v, func(i sema.CallableSymbol) bool { return classKindIs(ctx, lookupClassOf(ctx, i), sema.KindClass) })
		}
		if fromClass(implOnes) {
			r.Report(source, "MANY_IMPL_MEMBER_NOT_IMPLEMENTED", className, s.Name().String())
		} else {
			if canHaveAbstract && fromClass(abstractOnes) {
				return
			}
			r.Report(source, "MANY_INTERFACES_MEMBER_NOT_IMPLEMENTED", className, s.Name().String())
		}
	}
}
