package checkers

// Port of crates/kestrel_resolve/src/checkers/targets (kotlinc 2.4.21 KotlinTarget.kt,
// AnnotationTargetLists.kt, getActualTargetList of FirHelpers.kt and FirProperty.hasBackingField
// / hasAnnotatableBackingField of declarationAttributes.kt).

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// kotlinTarget is KotlinTarget.
type kotlinTarget uint8

const (
	tClass kotlinTarget = iota
	tAnnotationClass
	tTypeParameter
	tProperty
	tField
	tLocalVariable
	tValueParameter
	tConstructor
	tFunction
	tPropertyGetter
	tPropertySetter
	tType
	tExpression
	tFile
	tTypealias
	tTypeProjection
	tStarProjection
	tPropertyParameter
	tClassOnly
	tObject
	tStandaloneObject
	tCompanionObject
	tInterface
	tEnumClass
	tEnumEntry
	tLocalClass
	tLocalFunction
	tMemberFunction
	tCompanionMemberFunction
	tTopLevelFunction
	tCompanionExtensionFunction
	tMemberProperty
	tCompanionMemberProperty
	tMemberPropertyWithBackingField
	tMemberPropertyWithDelegate
	tMemberPropertyWithoutFieldOrDelegate
	tTopLevelProperty
	tCompanionExtensionProperty
	tTopLevelPropertyWithBackingField
	tTopLevelPropertyWithDelegate
	tTopLevelPropertyWithoutFieldOrDelegate
	tBackingField
	tInitializer
	tDestructuringDeclaration
	tLambdaExpression
	tAnonymousFunction
	tObjectLiteral
	kotlinTargetCount
)

var kotlinTargetIdents = [...]string{"Class", "AnnotationClass", "TypeParameter", "Property", "Field", "LocalVariable", "ValueParameter",
	"Constructor", "Function", "PropertyGetter", "PropertySetter", "Type", "Expression", "File", "Typealias", "TypeProjection",
	"StarProjection", "PropertyParameter", "ClassOnly", "Object", "StandaloneObject", "CompanionObject", "Interface", "EnumClass",
	"EnumEntry", "LocalClass", "LocalFunction", "MemberFunction", "CompanionMemberFunction", "TopLevelFunction",
	"CompanionExtensionFunction", "MemberProperty", "CompanionMemberProperty", "MemberPropertyWithBackingField",
	"MemberPropertyWithDelegate", "MemberPropertyWithoutFieldOrDelegate", "TopLevelProperty", "CompanionExtensionProperty",
	"TopLevelPropertyWithBackingField", "TopLevelPropertyWithDelegate", "TopLevelPropertyWithoutFieldOrDelegate", "BackingField",
	"Initializer", "DestructuringDeclaration", "LambdaExpression", "AnonymousFunction", "ObjectLiteral"}

var kotlinTargetDescriptions = [...]string{"class", "annotation class", "type parameter", "property", "field", "local variable",
	"value parameter", "constructor", "function", "getter", "setter", "type usage", "expression", "file", "typealias",
	"type projection", "star projection", "property constructor parameter", "class", "object", "standalone object",
	"companion object", "interface", "enum class", "enum entry", "local class", "local function", "member function",
	"companion member function", "top level function", "companion extension function", "member property",
	"companion member property", "member property with backing field", "member property with delegate",
	"member property without backing field or delegate", "top level property", "companion extension property",
	"top level property with backing field", "top level property with delegate",
	"top level property without backing field or delegate", "backing field", "initializer", "destructuring declaration",
	"lambda expression", "anonymous function", "object literal"}

// kotlinTargetNames are KotlinTarget.name (MEMBER_PROPERTY, ...).
var kotlinTargetNames = func() [kotlinTargetCount]string {
	var out [kotlinTargetCount]string
	for i, id := range kotlinTargetIdents {
		var b strings.Builder
		for j, c := range id {
			if c >= 'A' && c <= 'Z' && j > 0 {
				b.WriteByte('_')
			}
			if c >= 'a' && c <= 'z' {
				c -= 'a' - 'A'
			}
			b.WriteRune(c)
		}
		out[i] = b.String()
	}
	return out
}()

func (t kotlinTarget) description() string { return kotlinTargetDescriptions[t] }
func (t kotlinTarget) name() string        { return kotlinTargetNames[t] }

// isDefault is KotlinTarget.isDefault.
func (t kotlinTarget) isDefault() bool {
	switch t {
	case tClass, tAnnotationClass, tProperty, tField, tLocalVariable, tValueParameter, tConstructor, tFunction, tPropertyGetter, tPropertySetter, tBackingField:
		return true
	}
	return false
}

// kotlinTargetFromName is KotlinTarget.entries.firstOrNull { it.name == name }.
func kotlinTargetFromName(name string) (kotlinTarget, bool) {
	for i, n := range kotlinTargetNames {
		if n == name {
			return kotlinTarget(i), true
		}
	}
	return 0, false
}

// defaultKotlinTargets are the targets with isDefault, in declaration order.
func defaultKotlinTargets() []kotlinTarget {
	var out []kotlinTarget
	for t := kotlinTarget(0); t < kotlinTargetCount; t++ {
		if t.isDefault() {
			out = append(out, t)
		}
	}
	return out
}

// useSiteMapping is KotlinTarget.USE_SITE_MAPPING.
func useSiteMapping(u hir.AnnotationUseSiteTarget) (kotlinTarget, bool) {
	switch u {
	case hir.TargetConstructorParameter, hir.TargetReceiver, hir.TargetSetterParameter:
		return tValueParameter, true
	case hir.TargetField, hir.TargetPropertyDelegateField:
		return tField, true
	case hir.TargetProperty:
		return tProperty, true
	case hir.TargetFile:
		return tFile, true
	case hir.TargetPropertyGetter:
		return tPropertyGetter, true
	case hir.TargetPropertySetter:
		return tPropertySetter, true
	}
	return 0, false
}

var (
	annotationClassTargetList = []kotlinTarget{tAnnotationClass, tClass}
	localClassTargetList      = []kotlinTarget{tLocalClass, tClass}
	classTargetList           = []kotlinTarget{tClassOnly, tClass}
	companionObjectTargetList = []kotlinTarget{tCompanionObject, tObject, tClass}
	objectTargetList          = []kotlinTarget{tStandaloneObject, tObject, tClass}
	interfaceTargetList       = []kotlinTarget{tInterface, tClass}
	enumTargetList            = []kotlinTarget{tEnumClass, tClass}
	enumEntryTargetList       = []kotlinTarget{tEnumEntry, tProperty, tField}
	propertySetterTargetList  = []kotlinTarget{tPropertySetter}
	propertyGetterTargetList  = []kotlinTarget{tPropertyGetter}
	functionTargetList        = []kotlinTarget{tFunction}
	fileTargetList            = []kotlinTarget{tFile}
)

// classActualTargets is KotlinTarget.classActualTargets.
func classActualTargets(kind sema.ClassKind, isInner, isCompanion, isLocal bool) []kotlinTarget {
	switch kind {
	case sema.KindAnnotationClass:
		return annotationClassTargetList
	case sema.KindClass:
		if !isInner && isLocal {
			return localClassTargetList
		}
		return classTargetList
	case sema.KindObject:
		if isCompanion {
			return companionObjectTargetList
		}
		return objectTargetList
	case sema.KindInterface:
		return interfaceTargetList
	case sema.KindEnumClass:
		if isLocal {
			return localClassTargetList
		}
		return enumTargetList
	}
	return enumEntryTargetList
}

// annotationTargetList is AnnotationTargetList.
type annotationTargetList struct {
	defaultTargets, canBeSubstituted, onlyWithUseSiteTarget []kotlinTarget
}

func targetsOf(ts ...kotlinTarget) annotationTargetList {
	return annotationTargetList{defaultTargets: ts}
}

func (l annotationTargetList) extra(ts ...kotlinTarget) annotationTargetList {
	l.canBeSubstituted = ts
	return l
}

func (l annotationTargetList) onlyWithUseSite(ts ...kotlinTarget) annotationTargetList {
	l.onlyWithUseSiteTarget = ts
	return l
}

func propertyTargetList(l annotationTargetList, backingField, delegate bool) annotationTargetList {
	if backingField {
		l = l.extra(tField)
	}
	if delegate {
		return l.onlyWithUseSite(tValueParameter, tPropertyGetter, tPropertySetter, tField)
	}
	return l.onlyWithUseSite(tValueParameter, tPropertyGetter, tPropertySetter)
}

func memberPropertyTargets(backingField, delegate, isCompanionMember bool) annotationTargetList {
	first := tMemberPropertyWithoutFieldOrDelegate
	if backingField {
		first = tMemberPropertyWithBackingField
	} else if delegate {
		first = tMemberPropertyWithDelegate
	}
	second := tMemberProperty
	if isCompanionMember {
		second = tCompanionMemberProperty
	}
	return propertyTargetList(targetsOf(first, second, tProperty), backingField, delegate)
}

func topLevelPropertyTargets(backingField, delegate, isCompanionExtension bool) annotationTargetList {
	first := tTopLevelPropertyWithoutFieldOrDelegate
	if backingField {
		first = tTopLevelPropertyWithBackingField
	} else if delegate {
		first = tTopLevelPropertyWithDelegate
	}
	second := tTopLevelProperty
	if isCompanionExtension {
		second = tCompanionExtensionProperty
	}
	return propertyTargetList(targetsOf(first, second, tProperty), backingField, delegate)
}

func valueParameterWithValTargets() annotationTargetList {
	return targetsOf(tValueParameter, tProperty, tMemberProperty, tPropertyParameter).extra(tField).onlyWithUseSite(tPropertyGetter, tPropertySetter)
}

// declPosition are the facts about a declaration's position that getActualTargetList reads.
type declPosition struct {
	isMember, inAnnotationClass, isAbstract bool
}

// declPositionOf is the position of a declaration in owner (the last containing declaration).
func declPositionOf(r *resolver.Resolver, owner *hir.Decl, symbol Sym) declPosition {
	var pos declPosition
	if owner != nil {
		if k, ok := owner.Kind.(*hir.ClassDecl); ok {
			pos.isMember = true
			pos.inAnnotationClass = k.ClassKind == sema.KindAnnotationClass
		}
	}
	if symbol.Kind == resolver.DeclCallable {
		pos.isAbstract = resolver.CallableStatus(r, symbol.Callable).Modality == sema.Abstract
	}
	return pos
}

// actualTargetList is getActualTargetList(container) for a declaration.
func actualTargetList(ctx *Context, a Arena, d *hir.Decl, pos declPosition) annotationTargetList {
	switch k := d.Kind.(type) {
	case *hir.ClassDecl:
		if k.IsAnonymousObject {
			if d.Source.IsDesugared(sema.DEnumInitializer) {
				return targetsOf(enumEntryTargetList...)
			}
			return targetsOf(tObjectLiteral, tClass, tExpression)
		}
		return targetsOf(classActualTargets(k.ClassKind, d.Modifiers.Has(hir.ModInner), d.Modifiers.Has(hir.ModCompanion), k.IsLocal)...)
	case *hir.EnumEntryDecl:
		return targetsOf(enumEntryTargetList...)
	case *hir.PropertyDecl:
		if d.Modifiers.Has(hir.ModLocal) || k.IsCatchParameter || k.IsForLoopParameter || (k.IsDestructuringContainer && k.IsLocal) {
			switch {
			case k.IsDestructuringContainer:
				if supports(ctx, FeatureLocalVariableTargetedAnnotationOnDestructuring) {
					return targetsOf(tDestructuringDeclaration).extra(tLocalVariable)
				}
				return targetsOf(tDestructuringDeclaration)
			case k.IsCatchParameter:
				return targetsOf(tLocalVariable, tValueParameter)
			case k.IsForLoopParameter:
				return targetsOf(tValueParameter)
			}
			return targetsOf(tLocalVariable).onlyWithUseSite(tPropertySetter, tValueParameter)
		}
		if pos.isMember {
			if d.Source.IsDesugared(sema.DPropertyFromParameter) {
				return valueParameterWithValTargets()
			}
			return memberPropertyTargets(hasAnnotatableBackingField(ctx.Tree, a, d, pos.isAbstract), k.Delegate != nil, false)
		}
		isCompanionExtension := k.Receiver != nil && d.Modifiers.Has(hir.ModCompanion)
		return topLevelPropertyTargets(hasAnnotatableBackingField(ctx.Tree, a, d, pos.isAbstract), k.Delegate != nil, isCompanionExtension)
	case *hir.ValueParameterDecl:
		if k.HasValOrVar {
			return valueParameterWithValTargets()
		}
		return targetsOf(tValueParameter)
	case *hir.ConstructorDecl:
		return targetsOf(tConstructor)
	case *hir.AnonymousFunctionDecl:
		return targetsOf(tAnonymousFunction, tFunction, tExpression)
	case *hir.FunctionDecl:
		switch {
		case d.Modifiers.Has(hir.ModLocal):
			return targetsOf(tLocalFunction, tFunction).onlyWithUseSite(tValueParameter)
		case pos.isMember:
			return targetsOf(tMemberFunction, tFunction).onlyWithUseSite(tValueParameter)
		case k.Receiver != nil && d.Modifiers.Has(hir.ModCompanion):
			return targetsOf(tCompanionExtensionFunction, tFunction).onlyWithUseSite(tValueParameter)
		}
		return targetsOf(tTopLevelFunction, tFunction).onlyWithUseSite(tValueParameter)
	case *hir.TypeAliasDecl:
		return targetsOf(tTypealias)
	case *hir.AccessorDecl:
		if k.IsGetter {
			return targetsOf(tPropertyGetter)
		}
		return targetsOf(tPropertySetter)
	case *hir.BackingFieldDecl:
		if pos.inAnnotationClass {
			return memberPropertyTargets(false, false, false)
		}
		return targetsOf(tBackingField).extra(tField)
	case *hir.TypeParameterDecl:
		return targetsOf(tTypeParameter)
	case *hir.AnonymousInitializerDecl:
		return targetsOf(tInitializer)
	}
	return targetsOf()
}

// hasAnnotatableBackingField is FirProperty.hasAnnotatableBackingField.
func hasAnnotatableBackingField(tree *syntax.Tree, a Arena, d *hir.Decl, isAbstract bool) bool {
	p, ok := d.Kind.(*hir.PropertyDecl)
	return ok && syntacticHasBackingField(tree, a, d, isAbstract) && !(!p.IsVar && d.Modifiers.Has(hir.ModLateinit))
}

// syntacticHasBackingField is FirProperty.hasBackingField for a source property, with
// isReferredViaField recovered from the accessor bodies.
func syntacticHasBackingField(tree *syntax.Tree, a Arena, d *hir.Decl, isAbstract bool) bool {
	p, ok := d.Kind.(*hir.PropertyDecl)
	if !ok || isAbstract || d.Modifiers.Has(hir.ModAbstract) || d.Modifiers.Has(hir.ModExpect) || p.Delegate != nil {
		return false
	}
	if p.BackingField != 0 {
		if bf, ok := a.Decl(p.BackingField).Kind.(*hir.BackingFieldDecl); ok && !bf.IsDefault {
			return true
		}
	}
	type accessorFacts struct {
		hasBody, isAbstract bool
		source              hir.Source
	}
	accessor := func(id sema.DeclId) accessorFacts {
		decl := a.Decl(id)
		f := accessorFacts{source: decl.Source}
		if acc, ok := decl.Kind.(*hir.AccessorDecl); ok {
			f.hasBody, f.isAbstract = acc.Body != nil, decl.Modifiers.Has(hir.ModAbstract)
		}
		return f
	}
	if p.Getter == 0 {
		return true
	}
	getter := accessor(p.Getter)
	if p.IsVar && p.Setter == 0 {
		return true
	}
	if p.Setter != 0 {
		if s := accessor(p.Setter); !s.hasBody && !s.isAbstract {
			return true
		}
	}
	if !getter.hasBody && !getter.isAbstract {
		return true
	}
	return refersToField(tree, getter.source.Src) || (p.Setter != 0 && refersToField(tree, accessor(p.Setter).source.Src))
}

// refersToField: an accessor body mentions `field` (isReferredViaField).
func refersToField(tree *syntax.Tree, src sema.Src) bool {
	if src.IsNone() || tree == nil {
		return false
	}
	n := syntax.NodeID(src)
	if tree.Kind(n) != syntax.PROPERTY_ACCESSOR {
		return false
	}
	for c, e := n+1, tree.SubtreeEnd(n); c < e; c++ {
		if tree.Kind(c) == syntax.REFERENCE_EXPRESSION && tree.Str(c) == "field" {
			return true
		}
	}
	return false
}
