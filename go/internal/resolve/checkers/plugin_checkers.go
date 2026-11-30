package checkers

// The checkers of the emulated compiler plugins, registered after the generated registry (the
// Rust port has none): FirNoArgDeclarationChecker of kotlinc 2.4.21's no-arg plugin
// (plugins/noarg/noarg.k2; Kotlin project, Apache License 2.0).

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/resolve/firjava"
	"github.com/agatan/ktrs/go/internal/resolve/resolver"
	"github.com/agatan/ktrs/go/internal/sema"
)

func init() {
	JVM.Declarations.RegularClass = append(JVM.Declarations.RegularClass, noArgDeclarationChecker)
}

// noArgDeclarationChecker is FirNoArgDeclarationChecker: a class annotated for no-arg must not
// be inner or local, and its superclass must have a zero-argument constructor (all parameters
// with defaults) unless no-arg generates one there too. Local classes are never matched by the
// plugin predicates here (as in the Rust port), so NOARG_ON_LOCAL_CLASS_ERROR is not reported.
func noArgDeclarationChecker(ctx *Context, d *DeclNode, r *Reporter) {
	k, ok := d.Decl.Kind.(*hir.ClassDecl)
	if !ok || k.IsAnonymousObject || k.ClassKind != sema.KindClass || d.Symbol.Kind != resolver.DeclClass {
		return
	}
	class := d.Symbol.Class
	if !ctx.R.NoArgAnnotated(ctx.Session, class) {
		return
	}
	switch {
	case d.Decl.Modifiers.Has(hir.ModInner):
		r.Report(d.Decl.Source, "NOARG_ON_INNER_CLASS_ERROR")
	case k.IsLocal:
		r.Report(d.Decl.Source, "NOARG_ON_LOCAL_CLASS_ERROR")
	}
	// getSuperClassSymbolOrAny: Any has a zero-argument constructor.
	var super sema.ClassSymbol
	for _, t := range ctx.R.Supertypes(class) {
		if t.Kind() != sema.KClass {
			continue
		}
		s, ok := ctx.R.ClassLike(ctx.Session, t.ClassId())
		if !ok {
			continue
		}
		if kind, ok := ctx.R.ClassKind(s); ok && kind != sema.KindInterface && kind != sema.KindAnnotationClass {
			super = s
			break
		}
	}
	if super == 0 || hasNoArgConstructor(super) || ctx.R.NoArgAnnotated(ctx.Session, super) {
		return
	}
	r.Report(d.Decl.Source, "NO_NOARG_CONSTRUCTOR_IN_SUPERCLASS")
}

// hasNoArgConstructor: a constructor whose value parameters all have defaults
// (isNoArgConstructor).
func hasNoArgConstructor(class sema.ClassSymbol) bool {
	firjava.EnsureMembers(class)
	members, ok := class.Data().Members.Get()
	if !ok {
		// Members not known (e.g. a library class without them): no claim.
		return true
	}
	for _, c := range members.Constructors {
		sig, ok := c.Data().Signature.Get()
		if !ok || sig == nil {
			return true
		}
		all := true
		for _, p := range sig.ValueParameters {
			all = all && p.HasDefault
		}
		if all {
			return true
		}
	}
	return false
}
