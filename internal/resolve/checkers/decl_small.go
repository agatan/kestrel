package checkers

// Small declaration checkers: FirTailrecFunctionChecker, FirOpenMemberChecker,
// FirInapplicableLateinitChecker (via crates/kestrel_resolve/src/checkers/declaration/{tailrec,
// open_member,lateinit}.rs).

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// tailrecFunctionChecker is FirTailrecFunctionChecker (the declaration part).
func tailrecFunctionChecker(ctx *Context, d *DeclNode, r *Reporter) {
	c, ok := d.Callable()
	if !ok {
		return
	}
	st, ok := c.Data().Status.Get()
	if !ok || !st.Has(sema.StatusTailrec) {
		return
	}
	if !(isEffectivelyFinal(ctx, c, st.Modality) || st.Visibility == sema.Private) {
		r.Report(d.Decl.Source, "TAILREC_ON_VIRTUAL_MEMBER_ERROR")
	}
}

func isEffectivelyFinal(ctx *Context, c sema.CallableSymbol, m sema.Modality) bool {
	if m == sema.Final {
		return true
	}
	id := c.Data().DispatchClass
	if id == 0 {
		return true
	}
	class, ok := ctx.R.ClassLike(ctx.Session, id)
	if !ok {
		return true
	}
	if k, ok := ctx.R.ClassKind(class); ok && k == sema.KindEnumClass {
		return false
	}
	return ctx.R.ClassStatus(class).Modality == sema.Final
}

// openMemberChecker is FirOpenMemberChecker.
func openMemberChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	class, ok := d.Class()
	// canHaveOpenMembers
	if !ok || ctx.R.Modality(class) != sema.Final || k.ClassKind == sema.KindEnumClass {
		return
	}
	for _, m := range k.Declarations {
		member := d.Arena.Decl(m)
		// Marking a constructor `open` is WRONG_MODIFIER_TARGET; nested classes are no callables.
		switch member.Kind.(type) {
		case *hir.FunctionDecl, *hir.PropertyDecl, *hir.EnumEntryDecl:
		default:
			continue
		}
		s := ctx.SymbolOf(d.Arena, m)
		if s.Kind != resolver.DeclCallable {
			continue
		}
		// shouldReportOpenFromSource
		fromSource := member.Source.IsReal() || member.Source.IsDesugared(sema.DPropertyFromParameter)
		report := false
		if k.ClassKind == sema.KindAnnotationClass {
			st := resolver.CallableStatus(ctx.R, s.Callable)
			report = st.Modality == sema.Open && !st.Has(sema.StatusOverride)
		}
		report = report || member.Modifiers.Has(hir.ModOpen) && fromSource
		if report {
			factory := "NON_FINAL_MEMBER_IN_FINAL_CLASS"
			if k.ClassKind == sema.KindObject {
				factory = "NON_FINAL_MEMBER_IN_OBJECT"
			}
			r.Report(member.Source, factory)
		}
	}
}

// inapplicableLateinitChecker is FirInapplicableLateinitChecker.
func inapplicableLateinitChecker(ctx *Context, d *DeclNode, r *Reporter) {
	p, ok := d.Decl.Kind.(*hir.PropertyDecl)
	if !ok || !d.Decl.Modifiers.Has(hir.ModLateinit) {
		return
	}
	symbol, ok := d.Callable()
	if !ok {
		return
	}
	ty, ok := symbol.Data().ReturnType.Get()
	if !ok || ty.IsError() {
		return
	}
	report := func(target string) { r.Report(d.Decl.Source, "INAPPLICABLE_LATEINIT_MODIFIER", target) }
	local := p.IsLocal
	pick := func(l, m string) string {
		if local {
			return l
		}
		return m
	}
	if !p.IsVar {
		report("is allowed only on mutable properties")
	}
	if p.Initializer != nil {
		report(pick("is not allowed on local variables with initializer", "is not allowed on properties with initializer"))
	}
	if p.Delegate != nil {
		report("is not allowed on delegated properties")
	}
	if ctx.Types().CanBeNull(ty, false) {
		report("is not allowed on properties of a type with nullable upper bound")
	}
	if ts.IsPrimitive(ty) {
		report(pick("is not allowed on local variables of primitive types", "is not allowed on properties of primitive types"))
	}
	custom := func(a sema.DeclId) bool {
		if a == 0 {
			return false
		}
		acc, ok := d.Arena.Decl(a).Kind.(*hir.AccessorDecl)
		return ok && !acc.IsDefault
	}
	if p.BackingField != 0 {
		if f, ok := d.Arena.Decl(p.BackingField).Kind.(*hir.BackingFieldDecl); ok && !f.IsDefault {
			report("must be moved to the field declaration")
		}
	}
	if (custom(p.Getter) || custom(p.Setter)) && p.Delegate == nil {
		report("is not allowed on properties with a custom getter or setter")
	}
	if p.Receiver != nil {
		report("is not allowed on extension properties")
	}
	if len(p.ContextParameters) != 0 {
		report("is not allowed on properties with context parameters")
	}
	if st, ok := symbol.Data().Status.Get(); ok && st.Modality == sema.Abstract {
		report("is not allowed on abstract properties")
	}
	if c, ok := classSymbol(ctx, ty); ok {
		if st, ok := c.Data().Status.Get(); ok && st.Has(sema.StatusValueClass) {
			variables := pick("local variables", "properties")
			l := fullyExpanded(ctx, ty).LowerBoundIfFlexible()
			if l.Kind() == sema.KClass && sema.StandardClassIDs().IsUnsignedType(l.ClassId()) {
				report(fmt.Sprintf("is not allowed on %s of unsigned types", variables))
			} else {
				report(fmt.Sprintf("is not allowed on %s of inline class types", variables))
			}
		}
	}
}
