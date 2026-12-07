package semantic

import (
	"slices"

	"github.com/agatan/kestrel/internal/syntax"
)

// WhenSubjectKind is the kind of `when` subject whose cases can be enumerated.
type WhenSubjectKind uint8

const (
	// WhenOther: no subject, or a subject type without a closed set of cases.
	WhenOther WhenSubjectKind = iota
	WhenEnum
	WhenSealed
	WhenBoolean
)

var whenSubjectKindNames = [...]string{"other", "enum", "sealed", "boolean"}

func (k WhenSubjectKind) String() string { return whenSubjectKindNames[k] }

// WhenInfo describes the cases a `when` expression covers.
type WhenInfo struct {
	Subject    Type
	HasSubject bool
	Kind       WhenSubjectKind
	HasElse    bool
	// Entries are the cases of the subject type: enum entry names, the FQ names of the direct
	// subclasses of a sealed type, or "true" and "false"; "null" is added for a nullable subject.
	// Covered are the entries some branch without a guard names explicitly (an `else` branch
	// covers none), Missing the others, both in the order of Entries.
	Entries, Covered, Missing []string
	// Exhaustive: an `else` branch, every entry covered, or the compiler found the `when`
	// exhaustive.
	Exhaustive bool
}

// When describes the `when` expression node of t (false for other nodes).
func (s Semantic) When(t *syntax.Tree, node syntax.NodeID) (WhenInfo, bool) {
	if t.Kind(node) != syntax.WHEN {
		return WhenInfo{}, false
	}
	var info WhenInfo
	var conditions []syntax.NodeID
	inParens := false
	for c := range codeChildren(t, node) {
		switch k := t.Kind(c); {
		case k == syntax.LPAR:
			inParens = true
		case k == syntax.RPAR:
			inParens = false
		case inParens:
			info.Subject, info.HasSubject = s.whenSubjectType(t, c)
		case k == syntax.WHEN_ENTRY:
			var entry []syntax.NodeID
			guarded := false
			for e := range codeChildren(t, c) {
				switch t.Kind(e) {
				case syntax.ELSE_KEYWORD:
					info.HasElse = true
				case syntax.WHEN_ENTRY_GUARD:
					guarded = true
				case syntax.WHEN_CONDITION_EXPRESSION, syntax.WHEN_CONDITION_IS_PATTERN:
					entry = append(entry, e)
				}
			}
			if !guarded {
				conditions = append(conditions, entry...)
			}
		}
	}
	if info.HasSubject {
		s.whenEntries(t, &info, conditions)
	}
	info.Exhaustive = info.HasElse || (info.Kind != WhenOther && len(info.Missing) == 0) || s.IsExhaustiveWhen(node)
	return info, true
}

func codeChildren(t *syntax.Tree, n syntax.NodeID) func(func(syntax.NodeID) bool) {
	return func(yield func(syntax.NodeID) bool) {
		end := t.SubtreeEnd(n)
		for c := n + 1; c < end; c = t.SubtreeEnd(c) {
			if !t.Kind(c).IsTrivia() && !yield(c) {
				return
			}
		}
	}
}

func lastCodeChild(t *syntax.Tree, n syntax.NodeID) (syntax.NodeID, bool) {
	var last syntax.NodeID
	found := false
	for c := range codeChildren(t, n) {
		last, found = c, true
	}
	return last, found
}

// whenSubjectType is the type of the subject: of the expression, or of the declared variable
// (`when (val x = f())`).
func (s Semantic) whenSubjectType(t *syntax.Tree, n syntax.NodeID) (Type, bool) {
	if t.Kind(n) == syntax.PROPERTY {
		if d, ok := s.Declaration(n); ok {
			if r, ok := d.ReturnType(); ok {
				return r, true
			}
		}
		init, ok := lastCodeChild(t, n)
		if !ok {
			return Type{}, false
		}
		n = init
	}
	return s.ExpressionType(n)
}

func unparenthesize(t *syntax.Tree, n syntax.NodeID) syntax.NodeID {
	for t.Kind(n) == syntax.PARENTHESIZED {
		var inner syntax.NodeID
		found := false
		for c := range codeChildren(t, n) {
			if k := t.Kind(c); k != syntax.LPAR && k != syntax.RPAR {
				inner, found = c, true
			}
		}
		if !found {
			return n
		}
		n = inner
	}
	return n
}

// whenCases are what the unguarded conditions cover.
type whenCases struct {
	// all: an `is T` condition with the subject's class a subtype of T.
	all, null bool
	// isTypes are the FQ names of the classes of `is` conditions.
	isTypes []string
	// values: enum entry names, "true"/"false", FQ names of objects compared with `==`.
	values []string
	// enumEntries are the compared enum entries as "<enum FQ name>.<entry>".
	enumEntries []string
}

func (s Semantic) whenEntries(t *syntax.Tree, info *WhenInfo, conditions []syntax.NodeID) {
	subject := info.Subject
	class, hasClass := subject.ClassSymbol()
	var entries []string
	var inheritors []Symbol
	switch {
	case subject.IsBoolean():
		info.Kind, entries = WhenBoolean, []string{"true", "false"}
	case hasClass && class.Kind() == KindEnumClass:
		info.Kind = WhenEnum
		for _, e := range class.EnumEntries() {
			entries = append(entries, e.Info().Name)
		}
	case hasClass && class.Kind().IsClassLike() && class.Info().Modality == Sealed:
		info.Kind, inheritors = WhenSealed, class.SealedInheritors()
		if class.Info().IsNonAbstractSealed {
			// Instances of the class itself are a case of their own.
			inheritors = append([]Symbol{class}, inheritors...)
		}
		for _, i := range inheritors {
			entries = append(entries, i.FqName())
		}
	}
	if info.Kind == WhenOther {
		return
	}
	nullable := subject.IsMarkedNullable()
	if nullable {
		entries = append(entries, "null")
	}
	cases := s.whenCases(t, conditions, class, hasClass)
	covered := func(i int, e string) bool {
		switch {
		case e == "null" && nullable && i == len(entries)-1:
			return cases.null
		case cases.all:
			return true
		case info.Kind == WhenSealed && inheritors[i].H == class.H:
			return slices.Contains(cases.values, e)
		case info.Kind == WhenSealed:
			return s.sealedCovered(inheritors[i], &cases, 0)
		}
		return slices.Contains(cases.values, e)
	}
	info.Entries = entries
	for i, e := range entries {
		if covered(i, e) {
			info.Covered = append(info.Covered, e)
		} else {
			info.Missing = append(info.Missing, e)
		}
	}
}

func (s Semantic) whenCases(t *syntax.Tree, conditions []syntax.NodeID, subjectClass Symbol, hasClass bool) whenCases {
	var cases whenCases
	for _, c := range conditions {
		if t.Kind(c) == syntax.WHEN_CONDITION_IS_PATTERN {
			negated, typeRef := false, syntax.NodeID(0)
			hasType := false
			for x := range codeChildren(t, c) {
				switch t.Kind(x) {
				case syntax.NOT_IS:
					negated = true
				case syntax.TYPE_REFERENCE:
					typeRef, hasType = x, true
				}
			}
			if negated || !hasType {
				continue
			}
			ty, ok := s.TypeReference(typeRef)
			if !ok {
				continue
			}
			if ty.IsMarkedNullable() {
				cases.null = true
			}
			fq, ok := ty.FqName()
			if !ok {
				continue
			}
			cases.isTypes = append(cases.isTypes, fq)
			if hasClass && subjectClass.IsSubtypeOf(fq) {
				cases.all = true
			}
			continue
		}
		expr, ok := lastCodeChild(t, c)
		if !ok {
			continue
		}
		expr = unparenthesize(t, expr)
		switch t.Kind(expr) {
		case syntax.NULL:
			cases.null = true
			continue
		case syntax.BOOLEAN_CONSTANT:
			cases.values = append(cases.values, t.Str(expr))
			continue
		}
		if e, ok := s.enumEntryReference(t, expr); ok {
			i := e.Info()
			cases.values = append(cases.values, i.Name)
			cases.enumEntries = append(cases.enumEntries, i.ContainingClass+"."+i.Name)
			continue
		}
		// A nullable object-typed value (`val o: Obj?`) may be null: it does not match Obj.
		if ty, ok := s.ExpressionType(expr); ok && !ty.CanBeNull() {
			if c, ok := ty.ClassSymbol(); ok && c.Kind() == KindObject {
				cases.values = append(cases.values, c.FqName())
			}
		}
	}
	return cases
}

// enumEntryReference is the enum entry an expression (`Role.ADMIN`, `ADMIN`) refers to.
func (s Semantic) enumEntryReference(t *syntax.Tree, expr syntax.NodeID) (Symbol, bool) {
	ref := expr
	if t.Kind(expr) == syntax.DOT_QUALIFIED_EXPRESSION {
		if sel, ok := lastCodeChild(t, expr); ok {
			ref = sel
		}
	}
	if r, ok := s.Reference(ref); ok && r.Kind() == KindEnumEntry {
		return r, true
	}
	return Symbol{}, false
}

// sealedCovered: the conditions cover the sealed inheritor: an `is` of it or of a supertype, a
// comparison with the object, (an enum) all of its entries compared, or (a sealed inheritor
// that is abstract) all of its own inheritors covered.
func (s Semantic) sealedCovered(class Symbol, cases *whenCases, depth int) bool {
	fq := class.FqName()
	if slices.Contains(cases.values, fq) || slices.ContainsFunc(cases.isTypes, class.IsSubtypeOf) {
		return true
	}
	if class.Kind() == KindEnumClass {
		entries := class.EnumEntries()
		return len(entries) > 0 && !slices.ContainsFunc(entries, func(e Symbol) bool { return !slices.Contains(cases.enumEntries, fq+"."+e.Info().Name) })
	}
	if i := class.Info(); depth > 16 || i.Modality != Sealed || i.IsNonAbstractSealed {
		return false
	}
	inheritors := class.SealedInheritors()
	return len(inheritors) > 0 && !slices.ContainsFunc(inheritors, func(i Symbol) bool { return !s.sealedCovered(i, cases, depth+1) })
}
