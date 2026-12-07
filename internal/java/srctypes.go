package java

// Port of crates/kestrel_java/src/source/types.rs: upstream java-direct's
// model/{JavaTypeOverAst,JavaAnnotationOverAst}.kt and
// JavaTypeResolver.recoverInheritedOuterTypeArguments (Kotlin project, Apache License 2.0).

import (
	"slices"

	"github.com/agatan/kestrel/internal/java/syntax"
	"github.com/agatan/kestrel/internal/sema"
)

func concatAnnotations(a, b []Annotation) []Annotation {
	if len(a) == 0 {
		return b
	}
	return append(slices.Clip(a), b...)
}

// javaType is createJavaType. member are the TYPE_USE annotations of the declaration's
// modifier list; they annotate the element type (JLS 9.7.4).
func (rs *resolver) javaType(sc *scope, t *syntax.TypeAst, member []Annotation) (Type, error) {
	switch t.Kind {
	case syntax.TyPrimitive:
		as, err := rs.annotations(sc, t.Annotations)
		if err != nil {
			return Type{}, err
		}
		return Type{Kind: TypePrimitive, Primitive: PrimitiveType(t.Prim), annotations: concatAnnotations(member, as)}, nil
	case syntax.TyArray:
		c, err := rs.javaType(sc, t.Component, member)
		if err != nil {
			return Type{}, err
		}
		as, err := rs.annotations(sc, t.Annotations)
		if err != nil {
			return Type{}, err
		}
		return Type{Kind: TypeArray, Component: &c, annotations: as}, nil
	case syntax.TyWildcard:
		as, err := rs.annotations(sc, t.Annotations)
		if err != nil {
			return Type{}, err
		}
		w := Type{Kind: TypeWildcard, IsExtends: t.Bound == nil || t.IsExtends, annotations: concatAnnotations(member, as)}
		if t.Bound != nil {
			b, err := rs.javaType(sc, t.Bound, nil)
			if err != nil {
				return Type{}, err
			}
			w.Bound = &b
		}
		return w, nil
	}
	ct, err := rs.classifierType(sc, t.Parts, member)
	if err != nil {
		return Type{}, err
	}
	return Type{Kind: TypeClassifier, Classifier: ct}, nil
}

// classifierType is JavaClassifierTypeOverAst. Annotations in front of a qualified name bind to
// its leftmost segment and are dropped; those in front of the last segment annotate the type.
func (rs *resolver) classifierType(sc *scope, parts []syntax.TypePart, member []Annotation) (*ClassifierType, error) {
	names := make([]sema.Name, len(parts))
	for i := range parts {
		names[i] = parts[i].Name.Name
	}
	cl, ok, err := rs.resolveClassifier(sc, names)
	if err != nil {
		return nil, err
	}
	if !ok {
		cl = Classifier{Kind: ClassifierUnresolved, Unresolved: namesFq(names)}
	}
	ct := &ClassifierType{Classifier: cl}
	as, err := rs.annotations(sc, parts[len(parts)-1].Annotations)
	if err != nil {
		return nil, err
	}
	ct.Annotations = concatAnnotations(member, as)
	args, err := rs.typeArguments(sc, parts, names, cl)
	if err != nil {
		return nil, err
	}
	for _, a := range args {
		if a == nil {
			ct.IsRaw = true
		}
	}
	if !ct.IsRaw && len(args) > 0 {
		ct.TypeArguments = make([]Type, len(args))
		for i, a := range args {
			ct.TypeArguments[i] = *a
		}
	}
	return ct, nil
}

func (rs *resolver) argsOf(sc *scope, p *syntax.TypePart) ([]*Type, error) {
	out := make([]*Type, 0, len(p.TypeArguments))
	for i := range p.TypeArguments {
		t, err := rs.javaType(sc, &p.TypeArguments[i], nil)
		if err != nil {
			return nil, err
		}
		out = append(out, &t)
	}
	return out, nil
}

func typeParamType(r TypeParameterRef) *Type {
	return &Type{Kind: TypeClassifier, Classifier: &ClassifierType{Classifier: Classifier{Kind: ClassifierTypeParameter, Param: r}}}
}

// typeArguments is computeTypeArguments: own arguments, then the enclosing instances' ones
// (explicit, implicit from the lexical scope, or recovered through supertypes); nil marks a
// missing argument.
func (rs *resolver) typeArguments(sc *scope, parts []syntax.TypePart, names []sema.Name, cl Classifier) ([]*Type, error) {
	s := rs.s
	explicit, err := rs.argsOf(sc, &parts[len(parts)-1])
	if err != nil {
		return nil, err
	}
	var id sema.ClassId
	var shape *ClassShape
	if cl.Kind == ClassifierClass {
		id = cl.Class
		if shape, err = s.ClassShape(id); err != nil {
			return nil, err
		}
	}
	ownCount := 0
	if shape != nil {
		ownCount = len(shape.TypeParameters)
	}
	own := explicit
	if shape != nil && len(explicit) < ownCount {
		own = make([]*Type, ownCount)
	}
	if len(parts) > 1 {
		var outerExplicit []*Type
		for i := len(parts) - 2; i >= 0; i-- {
			a, err := rs.argsOf(sc, &parts[i])
			if err != nil {
				return nil, err
			}
			outerExplicit = append(outerExplicit, a...)
		}
		if len(outerExplicit) > 0 {
			// Deviation from java-direct (which stops here): enclosing instances beyond the
			// written qualifier (`In<String>.Deep` inside `Outer<A>`) get their implicit
			// arguments, as in javac and PSI.
			written := len(outerExplicit)
			own = append(own, outerExplicit...)
			if cl.Kind == ClassifierClass {
				all, err := rs.allTypeParameterRefs(id)
				if err != nil {
					return nil, err
				}
				for i := ownCount + written; i < len(all); i++ {
					in, err := rs.isInScopeOfDeclaringClass(sc, all[i].Owner.Class)
					if err != nil {
						return nil, err
					}
					if in {
						own = append(own, typeParamType(all[i]))
					} else {
						own = append(own, nil)
					}
				}
			}
			return own, nil
		}
	}
	if shape == nil || shape.IsStatic {
		return own, nil
	}
	var outerTPs []TypeParameterRef
	anyOutOfScope := false
	for o, ok := id.Outer(); ok; {
		os, err := s.ClassShape(o)
		if err != nil {
			return nil, err
		}
		if os == nil {
			break
		}
		if len(os.TypeParameters) > 0 {
			in, err := rs.isInScopeOfDeclaringClass(sc, o)
			if err != nil {
				return nil, err
			}
			if !in {
				anyOutOfScope = true
			}
			for _, n := range os.TypeParameters {
				outerTPs = append(outerTPs, TypeParameterRef{Owner: TypeParameterOwner{Kind: OwnerClass, Class: o}, Name: n})
			}
		}
		if os.IsStatic {
			break
		}
		o, ok = o.Outer()
	}
	if len(outerTPs) == 0 {
		return own, nil
	}
	// Naming the enclosing class opts out of its implicit arguments (`Outer.Inner` is raw even
	// inside Outer); a qualifier that merely inherits the inner class takes them from its
	// supertypes.
	isQualified := len(names) > 1
	o, hasOuter := id.Outer()
	qualifiedByDeclaringOuter := isQualified && hasOuter && o.ShortName() == names[len(names)-2]
	if anyOutOfScope || isQualified {
		if !qualifiedByDeclaringOuter {
			recovered, ok, err := rs.recoverInheritedOuterTypeArguments(sc, id)
			if err != nil {
				return nil, err
			}
			if ok {
				for i := range recovered {
					own = append(own, &recovered[i])
				}
				return own, nil
			}
		}
		return append(own, make([]*Type, len(outerTPs))...), nil
	}
	for _, r := range outerTPs {
		own = append(own, typeParamType(r))
	}
	return own, nil
}

// isInScopeOfDeclaringClass: the reference is written inside declaring (so its type
// parameters denote the enclosing instance's ones).
func (rs *resolver) isInScopeOfDeclaringClass(sc *scope, declaring sema.ClassId) (bool, error) {
	for e := sc.containing; e != 0; e = outerOf(e) {
		if e == declaring {
			return true, nil
		}
		sh, err := rs.s.ClassShape(e)
		if err != nil {
			return false, err
		}
		if sh == nil || sh.IsStatic {
			return false, nil
		}
	}
	return false, nil
}

// allTypeParameterRefs are the type parameters a class type's arguments are for: own, then
// outer classes' up to the first static class.
func (rs *resolver) allTypeParameterRefs(id sema.ClassId) ([]TypeParameterRef, error) {
	var out []TypeParameterRef
	for c := id; c != 0; {
		sh, err := rs.s.ClassShape(c)
		if err != nil {
			return nil, err
		}
		if sh == nil {
			break
		}
		for _, n := range sh.TypeParameters {
			out = append(out, TypeParameterRef{Owner: TypeParameterOwner{Kind: OwnerClass, Class: c}, Name: n})
		}
		if sh.IsStatic {
			break
		}
		c = outerOf(c)
	}
	return out, nil
}

// recoverInheritedOuterTypeArguments is recoverInheritedOuterTypeArguments.
func (rs *resolver) recoverInheritedOuterTypeArguments(sc *scope, inner sema.ClassId) ([]Type, bool, error) {
	outer, ok := inner.Outer()
	if !ok {
		return nil, false, nil
	}
	for inheriting := sc.containing; inheriting != 0; inheriting = outerOf(inheriting) {
		sts, known, err := rs.supertypes(inheriting)
		if err != nil {
			return nil, false, err
		}
		if known {
			for i := range sts {
				visited := map[sema.ClassId]struct{}{}
				args, found, err := rs.findTypeArgsInHierarchy(&sts[i], outer, visited)
				if err != nil {
					return nil, false, err
				}
				if found {
					chain, err := rs.declarationChain(inheriting)
					if err != nil {
						return nil, false, err
					}
					out := make([]Type, len(args))
					for j := range args {
						out[j] = withinDeclarationChain(args[j], chain)
					}
					return out, true, nil
				}
			}
		}
		sh, err := rs.s.ClassShape(inheriting)
		if err != nil {
			return nil, false, err
		}
		if sh == nil || sh.IsStatic {
			break
		}
	}
	return nil, false, nil
}

func (rs *resolver) declarationChain(start sema.ClassId) ([]sema.ClassId, error) {
	var chain []sema.ClassId
	for c := start; c != 0; {
		chain = append(chain, c)
		sh, err := rs.s.ClassShape(c)
		if err != nil {
			return nil, err
		}
		if sh == nil || sh.IsStatic {
			break
		}
		c = outerOf(c)
	}
	return chain, nil
}

// withinDeclarationChain: a recovered type parameter outside the reference's declaration chain
// has no binding there: it becomes an unbounded wildcard (firBackedJavaType).
func withinDeclarationChain(t Type, chain []sema.ClassId) Type {
	if t.Kind == TypeClassifier && t.Classifier.Classifier.Kind == ClassifierTypeParameter {
		r := t.Classifier.Classifier.Param
		if r.Owner.Kind != OwnerClass || !slices.Contains(chain, r.Owner.Class) {
			return Type{Kind: TypeWildcard, IsExtends: true}
		}
	}
	return t
}

func (rs *resolver) findTypeArgsInHierarchy(t *ClassifierType, target sema.ClassId, visited map[sema.ClassId]struct{}) ([]Type, bool, error) {
	if t.Classifier.Kind != ClassifierClass {
		return nil, false, nil
	}
	id := t.Classifier.Class
	if id == target {
		return t.TypeArguments, true, nil
	}
	if _, ok := visited[id]; ok {
		return nil, false, nil
	}
	visited[id] = struct{}{}
	sts, known, err := rs.supertypes(id)
	if err != nil || !known {
		return nil, false, err
	}
	var params []TypeParameterRef
	if len(t.TypeArguments) > 0 {
		if params, err = rs.allTypeParameterRefs(id); err != nil {
			return nil, false, err
		}
	}
	for i := range sts {
		sub := substituteClassifier(&sts[i], params, t.TypeArguments)
		args, found, err := rs.findTypeArgsInHierarchy(sub, target, visited)
		if err != nil || found {
			return args, found, err
		}
	}
	return nil, false, nil
}

func substituteClassifier(t *ClassifierType, params []TypeParameterRef, args []Type) *ClassifierType {
	out := &ClassifierType{Classifier: t.Classifier, IsRaw: t.IsRaw, Annotations: t.Annotations}
	if len(t.TypeArguments) > 0 {
		out.TypeArguments = make([]Type, len(t.TypeArguments))
		for i := range t.TypeArguments {
			out.TypeArguments[i] = substitute(&t.TypeArguments[i], params, args)
		}
	}
	return out
}

func substitute(t *Type, params []TypeParameterRef, args []Type) Type {
	switch t.Kind {
	case TypeClassifier:
		if c := t.Classifier; c.Classifier.Kind == ClassifierTypeParameter {
			if i := slices.Index(params, c.Classifier.Param); i >= 0 && i < len(args) {
				return args[i]
			}
		}
		return Type{Kind: TypeClassifier, Classifier: substituteClassifier(t.Classifier, params, args)}
	case TypeArray:
		c := substitute(t.Component, params, args)
		return Type{Kind: TypeArray, Component: &c, annotations: t.annotations}
	case TypeWildcard:
		w := Type{Kind: TypeWildcard, IsExtends: t.IsExtends, annotations: t.annotations}
		if t.Bound != nil {
			b := substitute(t.Bound, params, args)
			w.Bound = &b
		}
		return w
	}
	return *t
}

// typeParameters is computeTypeParameters: bounds are resolved with all the declared type
// parameters in scope.
func (rs *resolver) typeParameters(sc *scope, tps []syntax.TypeParameterAst, owner TypeParameterOwner) ([]TypeParameter, error) {
	if len(tps) == 0 {
		return nil, nil
	}
	sc = sc.withOwnTypeParameters(tps, owner)
	out := make([]TypeParameter, len(tps))
	for i := range tps {
		out[i].Name = tps[i].Name.Name
		for j := range tps[i].Bounds {
			t, err := rs.javaType(sc, &tps[i].Bounds[j], nil)
			if err != nil {
				return nil, err
			}
			if t.Kind == TypeClassifier {
				out[i].UpperBounds = append(out[i].UpperBounds, *t.Classifier)
			}
		}
		as, err := rs.annotations(sc, tps[i].Annotations)
		if err != nil {
			return nil, err
		}
		out[i].Annotations = as
	}
	return out, nil
}

func (rs *resolver) valueParameter(sc *scope, p *syntax.ParameterAst) (ValueParameter, error) {
	as, err := rs.annotations(sc, p.Modifiers.Annotations)
	if err != nil {
		return ValueParameter{}, err
	}
	typeUse, err := rs.typeUseOnly(as)
	if err != nil {
		return ValueParameter{}, err
	}
	t, err := rs.javaType(sc, &p.Type, typeUse)
	if err != nil {
		return ValueParameter{}, err
	}
	return ValueParameter{Name: p.Name.Name, Type: t, Annotations: as, IsVararg: p.IsVarargs, IsFromSource: true, Source: spanPtr(p.Span)}, nil
}

// typeUseOnly are the member annotations whose class declares @Target(TYPE_USE); these also
// annotate the type.
func (rs *resolver) typeUseOnly(as []Annotation) ([]Annotation, error) {
	var out []Annotation
	for i := range as {
		if as[i].ClassId == 0 {
			continue
		}
		ok, err := rs.isTypeUseAnnotation(as[i].ClassId)
		if err != nil {
			return nil, err
		}
		if ok {
			out = append(out, as[i])
		}
	}
	return out, nil
}

func (rs *resolver) annotations(sc *scope, list []syntax.AnnotationAst) ([]Annotation, error) {
	if len(list) == 0 {
		return nil, nil
	}
	out := make([]Annotation, len(list))
	for i := range list {
		a, err := rs.annotation(sc, &list[i])
		if err != nil {
			return nil, err
		}
		out[i] = a
	}
	return out, nil
}

// annotation is JavaAnnotationOverAst.
func (rs *resolver) annotation(sc *scope, a *syntax.AnnotationAst) (Annotation, error) {
	var out Annotation
	if len(a.Name) > 0 {
		// A nameless annotation (`@()`) has no class (PsiAnnotation.qualifiedName == null).
		names := make([]sema.Name, len(a.Name))
		for i := range a.Name {
			names[i] = a.Name[i].Name
		}
		id, err := rs.annotationClassId(sc, names)
		if err != nil {
			return Annotation{}, err
		}
		out.ClassId = id
	}
	if len(a.Arguments) > 0 {
		out.Arguments = make([]AnnotationArgument, len(a.Arguments))
	}
	for i := range a.Arguments {
		var name sema.Name
		if a.Arguments[i].Name != nil {
			name = a.Arguments[i].Name.Name
		}
		arg, err := rs.annotationArgument(sc, name, &a.Arguments[i].Value)
		if err != nil {
			return Annotation{}, err
		}
		out.Arguments[i] = arg
	}
	return out, nil
}

func (rs *resolver) annotationClassId(sc *scope, names []sema.Name) (sema.ClassId, error) {
	id, err := rs.resolve(sc, names)
	if err != nil || id != 0 {
		return id, err
	}
	if len(names) > 1 {
		return topLevelClassId(namesFq(names).String()), nil
	}
	if fq, ok := sc.file.imports.simple[names[0]]; ok {
		return topLevelClassId(fq.String()), nil
	}
	if fq, ok := sc.file.imports.staticSingle[names[0]]; ok {
		return topLevelClassId(fq.String()), nil
	}
	return sema.TopLevelClassId(sema.FqRoot, names[0]), nil
}

// annotationArgument is createAnnotationArgumentFromValue.
func (rs *resolver) annotationArgument(sc *scope, name sema.Name, v *syntax.Expr) (AnnotationArgument, error) {
	out := AnnotationArgument{Name: name}
	switch v.Kind {
	case syntax.ELiteral:
		out.Value = AnnotationArgumentValue{Kind: ArgLiteral, Literal: literalConstant(v.Lit, sc.file.Text[v.Span.Start:v.Span.End])}
	case syntax.EArrayInit:
		elems := make([]AnnotationArgument, len(v.Elements))
		for i := range v.Elements {
			e, err := rs.annotationArgument(sc, 0, &v.Elements[i])
			if err != nil {
				return out, err
			}
			elems[i] = e
		}
		out.Value = AnnotationArgumentValue{Kind: ArgArray, Elements: elems}
	case syntax.EName:
		// A constant (Java static final or Kotlin const val) or else an enum entry.
		c, err := rs.evaluateConstant(sc, v)
		if err != nil {
			return out, err
		}
		if c != nil {
			out.Value = AnnotationArgumentValue{Kind: ArgLiteral, Literal: c}
			break
		}
		parts := make([]sema.Name, len(v.Names))
		for i := range v.Names {
			parts[i] = v.Names[i].Name
		}
		if out.Value, err = rs.enumValue(sc, parts); err != nil {
			return out, err
		}
	case syntax.EClassLiteral:
		t, err := rs.javaType(sc, v.Type, nil)
		if err != nil {
			return out, err
		}
		out.Value = AnnotationArgumentValue{Kind: ArgClassObject, ClassObject: &t}
	case syntax.EAnnotation:
		a, err := rs.annotation(sc, v.Annotation)
		if err != nil {
			return out, err
		}
		out.Value = AnnotationArgumentValue{Kind: ArgAnnotation, Annotation: &a}
	case syntax.EUnary, syntax.EBinary, syntax.EParen, syntax.ECast, syntax.EConditional:
		c, err := rs.evaluateConstant(sc, v)
		if err != nil {
			return out, err
		}
		out.Value = AnnotationArgumentValue{Kind: ArgLiteral, Literal: c}
	default:
		out.Value = AnnotationArgumentValue{Kind: ArgUnknown}
	}
	return out, nil
}

// enumValue is JavaEnumValueAnnotationArgumentOverAst.
func (rs *resolver) enumValue(sc *scope, parts []sema.Name) (AnnotationArgumentValue, error) {
	var classParts []sema.Name
	var entry sema.Name
	if len(parts) > 1 {
		classParts, entry = parts[:len(parts)-1], parts[len(parts)-1]
	} else {
		fq, ok := sc.file.imports.staticSingle[parts[0]]
		var class sema.FqName
		if ok {
			class, ok = fq.Parent()
		}
		if !ok || class.IsRoot() {
			// Deviation from java-direct (single static imports only): a static on-demand
			// import also names the enum (as in javac and PSI), e.g. JDK's
			// `import static java.lang.annotation.ElementType.*; @Target(METHOD)`.
			id, err := rs.staticStarFieldOwner(sc, parts[0])
			return AnnotationArgumentValue{Kind: ArgEnumValue, EnumClass: id, EntryName: parts[0]}, err
		}
		classParts, entry = class.Segments(), fq.ShortName()
	}
	id, err := rs.resolve(sc, classParts)
	if err != nil {
		return AnnotationArgumentValue{}, err
	}
	if id == 0 && len(parts) > 1 {
		// An unresolved class named by a single-type import has the imported name (`import
		// kotlin.DeprecationLevel; ... DeprecationLevel.HIDDEN` with the Kotlin built-ins and no
		// class file), as an unresolved classifier's qualified name; else the written one.
		fq := namesFq(classParts)
		if imported, ok := sc.file.imports.simple[classParts[0]]; ok {
			fq = imported
			for _, n := range classParts[1:] {
				fq = fq.Child(n)
			}
		}
		id = topLevelClassId(fq.String())
	}
	// A static import that does not resolve gives no class (PSI: no qualifier): id stays 0.
	return AnnotationArgumentValue{Kind: ArgEnumValue, EnumClass: id, EntryName: entry}, nil
}
