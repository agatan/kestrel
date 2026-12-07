package checkers

// Port of crates/kestrel_resolve/src/checkers/expression/exhaustive_when.rs:
// FirExhaustiveWhenChecker (kotlinc 2.4.21).

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/firjava"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// exhaustiveWhenChecker is FirExhaustiveWhenChecker.
func exhaustiveWhenChecker(ctx *Context, e *ExprNode, r *Reporter) {
	w, ok := e.Expr.Kind.(*hir.When)
	if !ok {
		return
	}
	sourceKind, hasSource := ctx.nodeKind(e.Expr.Source)
	isIf := hasSource && sourceKind == syntax.IF
	if s := w.Exhaustiveness; s != nil {
		if s.Kind == hir.NotExhaustive {
			if !e.Expr.Source.Src.IsNone() {
				var subjectClass sema.ClassSymbol
				if s.SubjectType != 0 {
					subjectClass, _ = classSymbol(ctx, s.SubjectType)
				}
				switch {
				case w.UsedAsExpression && isIf:
					r.Report(e.Expr.Source, "INVALID_IF_AS_EXPRESSION")
				case w.UsedAsExpression && hasSource && sourceKind == syntax.WHEN:
					reportNoElseInWhen(ctx, e, s.Reasons, subjectClass, r)
				case !w.UsedAsExpression && subjectClass != 0:
					status := ctx.R.ClassStatus(subjectClass)
					isBoolean := s.SubjectType.Kind() == sema.KClass && s.SubjectType.ClassId() == sema.StandardClassIDs().Boolean
					kind, isClass := ctx.R.ClassKind(subjectClass)
					if status.Modality == sema.Sealed || (isClass && kind == sema.KindEnumClass) || isBoolean {
						reportNoElseInWhen(ctx, e, s.Reasons, subjectClass, r)
					}
				}
			}
		} else if isIf && w.UsedAsExpression {
			emptyThen := len(w.Branches) == 0
			if !emptyThen {
				res := e.Arena.Expr(w.Branches[0].Result)
				b, isBlock := res.Kind.(*hir.Block)
				emptyThen = res.Source.Src.IsNone() && isBlock && len(b.Statements) == 0
			}
			if emptyThen {
				r.Report(e.Expr.Source, "INVALID_IF_AS_EXPRESSION")
			}
		}
	}
	for i, b := range w.Branches {
		if _, ok := e.Arena.Expr(b.Condition).Kind.(*hir.ElseIfTrue); ok && i+1 < len(w.Branches) {
			r.Report(b.Source, "ELSE_MISPLACED_IN_WHEN")
		}
	}
	if w.Exhaustiveness != nil && w.Exhaustiveness.Kind == hir.RedundantlyExhaustive {
		for _, b := range w.Branches {
			if _, ok := e.Arena.Expr(b.Condition).Kind.(*hir.ElseIfTrue); ok && !b.Source.Src.IsNone() {
				r.Report(b.Source, "REDUNDANT_ELSE_IN_WHEN")
			}
		}
	}
}

func reportNoElseInWhen(ctx *Context, e *ExprNode, missing []hir.WhenMissingCase, subjectClass sema.ClassSymbol, r *Reporter) {
	if !supports(ctx, FeatureProperExhaustivenessCheckForJavaOpenSealedClass) && allJavaNonAbstractSealed(ctx, missing) {
		r.Report(e.Expr.Source, "MISSING_BRANCH_FOR_NON_ABSTRACT_SEALED_CLASS", renderMissingCases(missing))
		return
	}
	description := ""
	if subjectClass != 0 && ctx.R.ClassStatus(subjectClass).Has(sema.StatusExpect) {
		kind := "sealed"
		if k, ok := ctx.R.ClassKind(subjectClass); ok && k == sema.KindEnumClass {
			kind = "enum"
		}
		description = " ('when' with expect " + kind + " subject cannot be exhaustive without else branch)"
	}
	r.Report(e.Expr.Source, "NO_ELSE_IN_WHEN", renderMissingCases(missing), description)
}

func missingCase(c hir.WhenMissingCase) string {
	switch c.Kind {
	case hir.MissingNull:
		return "null"
	case hir.MissingBoolean:
		return strconv.FormatBool(c.Bool)
	case hir.MissingIsTypeCheck:
		args := ""
		if c.NumTypeArgs > 0 {
			stars := make([]string, c.NumTypeArgs)
			for i := range stars {
				stars[i] = "*"
			}
			args = "<" + strings.Join(stars, ", ") + ">"
		}
		t := c.ClassId.ShortName().String() + args
		if c.IsSingleton {
			return t
		}
		return "is " + t
	case hir.MissingEnumCheck:
		return c.Callable.Name.String()
	}
	return "unknown"
}

// renderMissingCases is WhenMissingCase rendering of NO_ELSE_IN_WHEN.
func renderMissingCases(cases []hir.WhenMissingCase) string {
	if len(cases) == 1 && cases[0].Kind == hir.MissingUnknown {
		return "an 'else' branch"
	}
	const limit = 7
	var parts []string
	for i, c := range cases {
		if i == limit {
			break
		}
		parts = append(parts, "'"+missingCase(c)+"'")
	}
	if len(cases) > limit {
		parts = append(parts, "...")
	}
	branches := "branch"
	if len(cases) > 1 {
		branches = "branches"
	}
	return "the " + strings.Join(parts, ", ") + " " + branches + " or an 'else' branch"
}

// allJavaNonAbstractSealed: every missing case is an `is` check of a non-abstract sealed Java
// class (an empty list is not).
func allJavaNonAbstractSealed(ctx *Context, missing []hir.WhenMissingCase) bool {
	for _, m := range missing {
		if m.Kind != hir.MissingIsTypeCheck || !isJavaNonAbstractSealed(ctx, m.ClassId) {
			return false
		}
	}
	return true
}

func isJavaNonAbstractSealed(ctx *Context, id sema.ClassId) bool {
	c, ok := ctx.classLike(id)
	if !ok {
		return false
	}
	info := firjava.JavaClassInfo(c)
	return info != nil && info.IsNonAbstractSealed
}

// isAllowedJavaNonAbstractSealedClass is isAllowedJavaNonAbstractSealedClass.
func isAllowedJavaNonAbstractSealedClass(ctx *Context, class sema.ClassSymbol) bool {
	info := firjava.JavaClassInfo(class)
	return info != nil && info.IsNonAbstractSealed && supports(ctx, FeatureAllowCallingJavaOpenSealedClassConstructor)
}
