package rawbuilder

// Port of crates/kestrel_hir_builder/src/declarations.rs: the declaration visitors of
// PsiRawFirBuilder.kt (visitKtFile, visitClassOrObject, extractSuperTypeListEntriesTo,
// toFirConstructor, toFirEnumEntry, visitNamedFunction, visitLambdaExpression, toFirProperty,
// toFirPropertyAccessor, toFirBackingField, toFirValueParameter, ...), DataClassMembersGenerator,
// generateAccessorsByDelegate (ConversionUtils.kt) and the enum member generators
// (fir/tree/EnumClassUtils.kt).

import (
	"strings"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

var modifierBits = map[syntax.Kind]hir.Modifiers{
	syntax.PUBLIC_KEYWORD: hir.ModPublic, syntax.PROTECTED_KEYWORD: hir.ModProtected, syntax.PRIVATE_KEYWORD: hir.ModPrivate,
	syntax.INTERNAL_KEYWORD: hir.ModInternal, syntax.EXPECT_KEYWORD: hir.ModExpect, syntax.ACTUAL_KEYWORD: hir.ModActual,
	syntax.FINAL_KEYWORD: hir.ModFinal, syntax.OPEN_KEYWORD: hir.ModOpen, syntax.ABSTRACT_KEYWORD: hir.ModAbstract,
	syntax.SEALED_KEYWORD: hir.ModSealed, syntax.CONST_KEYWORD: hir.ModConst, syntax.EXTERNAL_KEYWORD: hir.ModExternal,
	syntax.OVERRIDE_KEYWORD: hir.ModOverride, syntax.LATEINIT_KEYWORD: hir.ModLateinit, syntax.TAILREC_KEYWORD: hir.ModTailrec,
	syntax.VARARG_KEYWORD: hir.ModVararg, syntax.SUSPEND_KEYWORD: hir.ModSuspend, syntax.INNER_KEYWORD: hir.ModInner,
	syntax.ENUM_KEYWORD: hir.ModEnum, syntax.ANNOTATION_KEYWORD: hir.ModAnnotation, syntax.FUN_KEYWORD: hir.ModFun,
	syntax.COMPANION_KEYWORD: hir.ModCompanion, syntax.INLINE_KEYWORD: hir.ModInline, syntax.VALUE_KEYWORD: hir.ModValue,
	syntax.INFIX_KEYWORD: hir.ModInfix, syntax.OPERATOR_KEYWORD: hir.ModOperator, syntax.DATA_KEYWORD: hir.ModData,
	syntax.OUT_KEYWORD: hir.ModOut, syntax.IN_KEYWORD: hir.ModIn, syntax.REIFIED_KEYWORD: hir.ModReified,
	syntax.NOINLINE_KEYWORD: hir.ModNoinline, syntax.CROSSINLINE_KEYWORD: hir.ModCrossinline, syntax.ERROR_KEYWORD: hir.ModError,
}

// modifiersOf are the declared modifier keywords as Modifiers bits.
func modifiersOf(t *syntax.Tree, list ast.KtModifierList, ok bool) hir.Modifiers {
	var m hir.Modifiers
	if !ok {
		return m
	}
	n := list.Node()
	for c := n + 1; c < t.SubtreeEnd(n); c = t.SubtreeEnd(c) {
		if k := t.Kind(c); k.IsModifierKeyword() {
			m |= modifierBits[k]
		}
	}
	return m
}

const (
	visibilityBits = hir.ModPublic | hir.ModProtected | hir.ModPrivate | hir.ModInternal
	modalityBits   = hir.ModFinal | hir.ModOpen | hir.ModAbstract | hir.ModSealed
)

// superTypes is the super type information computed by extractSuperTypeListEntriesTo.
type superTypes struct {
	superTypes         []sema.TypeRefId
	delegatedSuperType typeRefLoc
	declarations       []sema.DeclId
	delegateFields     []hir.DelegateField
	primaryConstructor sema.DeclId
}

func (b *builder) mods(list ast.KtModifierList, ok bool) hir.Modifiers {
	return modifiersOf(b.t, list, ok)
}

// ============================================================================ file

// visitKtFile is visitKtFile.
func (b *builder) visitKtFile(fileId sema.FileId) *hir.File {
	t := b.t
	file, ok := ast.AsKtFile(t, 0)
	if !ok || t.Len() == 0 {
		return b.finish(fileId, sema.FqRoot, sema.SourceNone, nil, nil, nil)
	}
	pkg := sema.FqRoot
	packageSource := sema.SourceNone
	if p, ok := file.PackageDirective(t); ok {
		// KtPackageDirective.fqName = FqName(qualifiedName): the names joined with dots and
		// split again, so a quoted name with a dot is two segments.
		var names []string
		for _, n := range p.PackageNames(t) {
			names = append(names, n.ReferencedName(t))
		}
		pkg = sema.ParseFqName(strings.Join(names, "."))
		packageSource = b.src(p.Node())
	}
	b.ctx.packageFqName = pkg
	var fileAnnotations []sema.ExprId
	b.withContainer(false, func() {
		if l, ok := file.FileAnnotationList(t); ok {
			fileAnnotations = b.convertAnnotationEntries(collect(l.AnnotationEntries(t)))
		}
	})
	var imports []hir.Import
	for _, directive := range collect(file.ImportDirectives(t)) {
		imp := hir.Import{Source: b.src(directive.Node()), IsAllUnder: directive.IsAllUnder(t), AliasSource: sema.SourceNone}
		if segs, ok := directive.ImportedFqNameSegments(t); ok {
			fq := sema.FqRoot
			for _, s := range segs {
				fq = fq.Child(sema.Identifier(s))
			}
			imp.FqName = fq
		}
		if a, ok := directive.AliasName(t); ok {
			imp.Alias = sema.Identifier(a)
		}
		if a, ok := directive.Alias(t); ok {
			imp.AliasSource = b.src(a.Node())
		}
		imports = append(imports, imp)
	}
	var declarations []sema.DeclId
	for _, declaration := range collect(file.Declarations(t)) {
		switch t.Kind(declaration.Node()) {
		case syntax.SCRIPT:
			// Scripts are not supported (.kts).
		case syntax.DESTRUCTURING_DECLARATION:
			declarations = b.addNonLocalDestructuringDeclaration(declarations, ast.KtDestructuringDeclaration(declaration.Node()))
		default:
			if f, ok := b.convertElement(declaration.Node()); ok && f.isDecl {
				declarations = append(declarations, f.decl)
			}
		}
	}
	for _, dangling := range collect(file.DanglingModifierLists(t)) {
		declarations = append(declarations, b.buildErrorNonLocalDeclarationForDanglingModifierList(dangling))
	}
	return b.finish(fileId, pkg, packageSource, imports, fileAnnotations, declarations)
}

func (b *builder) finish(id sema.FileId, pkg sema.FqName, packageSource hir.Source, imports []hir.Import, fileAnnotations []sema.ExprId, declarations []sema.DeclId) *hir.File {
	f := &hir.File{Id: id, Package: pkg, PackageSource: packageSource, Imports: imports, FileAnnotations: fileAnnotations,
		Declarations: declarations, Arena: b.arena, Bodies: b.bodies}
	b.arena, b.bodies = hir.Body{}, nil
	return f
}

// ============================================================================ destructuring (non-local)

// addNonLocalDestructuringDeclaration is addNonLocalDestructuringDeclaration.
func (b *builder) addNonLocalDestructuringDeclaration(destination []sema.DeclId, destructuring ast.KtDestructuringDeclaration) []sema.DeclId {
	t := b.t
	isCompanionBlockMember := b.isDirectlyInsideCompanionBlock()
	source := b.src(destructuring.Node())
	// buildNonLocalDestructuringDeclarationContainer
	container := b.reserveDecl()
	var initializer *hir.Code
	var annotations []sema.ExprId
	b.withContainer(false, func() {
		i, ok := destructuring.Initializer(t)
		initializer = b.toInitializerExpression(i, ok, destructuring.Node())
		annotations = b.extractAnnotations(destructuring.AnnotationEntries(t))
	})
	if initializer == nil {
		c := b.withBody(func() sema.ExprId {
			return b.errorExpr(source, hir.SyntaxDiagnostic("Initializer required for destructuring declaration"))
		})
		initializer = &c
	}
	returnType := b.implicitType()
	modifiers := hir.ModPrivate | hir.ModFinal
	if isCompanionBlockMember {
		modifiers.Set(hir.ModStatic)
	}
	getterType := b.copyTypeRef(b.typeLoc(returnType), 0, false)
	getter := b.defaultGetter(source.WithKind(sema.DDefaultAccessorGetter), getterType, modifiers, nil)
	property := localProperty(returnType, initializer, false)
	property.IsLocal = b.ctx.inLocalContext
	property.Getter = getter
	property.IsDestructuringContainer = true
	b.setDecl(container, hir.Decl{Source: source, Name: nDestruct, Origin: hir.OriginDestructuringDeclarationContainer, Modifiers: modifiers, Annotations: annotations, Kind: property})
	destination = append(destination, container)
	statements := b.addDestructuringVariables(nil, destructuring, b.loc(container), false, false, true, isCompanionBlockMember)
	for _, s := range statements {
		e := s.Decl
		if p, ok := b.d(e).Kind.(*hir.PropertyDecl); ok {
			p.DestructuringContainer = container
		}
		destination = append(destination, e)
	}
	return destination
}

// ============================================================================ classes

// visitClassOrObject is visitClassOrObject.
func (b *builder) visitClassOrObject(classOrObject ast.KtClassOrObject) sema.DeclId {
	t := b.t
	isLocalWithinParent := !ast.KtDeclaration(classOrObject.Node()).IsClassBodyMember(t) && classOrObject.IsLocal(t)
	classIsExpect := classOrObject.HasExpectModifier(t) || b.ctx.containerIsExpect
	source := b.src(classOrObject.Node())
	name := safeName(classOrObject.Name(t))
	isCompanionBlockMember := b.isDirectlyInsideCompanionBlock()
	var declId sema.DeclId
	b.withChildClassName(name, classIsExpect, isLocalWithinParent, func() {
		classId := b.currentClassId()
		b.withContainer(false, func() {
			isLocal := b.ctx.inLocalContext
			classKind := sema.KindClass
			if t.Kind(classOrObject.Node()) == syntax.OBJECT_DECLARATION {
				classKind = sema.KindObject
			} else {
				c := ast.KtClass(classOrObject.Node())
				switch {
				case c.IsInterface(t):
					classKind = sema.KindInterface
				case c.IsEnum(t):
					classKind = sema.KindEnumClass
				case classOrObject.IsAnnotation(t):
					classKind = sema.KindAnnotationClass
				}
			}
			modifiers := b.mods(classOrObject.ModifierList(t))
			if isLocal {
				modifiers.Set(hir.ModLocal)
			}
			if classIsExpect {
				modifiers.Set(hir.ModExpect)
			}
			if isCompanionBlockMember {
				modifiers.Set(hir.ModInCompanionBlock)
			}
			typeParameters := b.convertTypeParameters(classOrObject.TypeParameters(t))
			isInner := modifiers.Has(hir.ModInner)
			declId = b.reserveDecl()
			b.withCapturedTypeParameters(isInner || isLocal, typeParameters, func() {
				annotations := b.extractAnnotations(classOrObject.AnnotationEntries(t))
				outerTypeParameters := b.appendOuterTypeParameters(true)
				delegatedSelfType := b.toDelegatedSelfType(classOrObject.Node(), classId, typeParameters, outerTypeParameters)
				b.ctx.dispatchReceiverTypesStack = append(b.ctx.dispatchReceiverTypesStack, classId)
				selfLoc := b.typeLoc(delegatedSelfType)
				st := b.extractSuperTypeListEntriesTo(classOrObject, source, &selfLoc, nil, classKind, classIsExpect, modifiers, classId)
				declarations := st.declarations
				// Properties from the primary constructor's val/var parameters.
				if pc, ok := classOrObject.PrimaryConstructor(t); ok && st.primaryConstructor != 0 {
					var firParams []sema.DeclId
					if c, ok := b.d(st.primaryConstructor).Kind.(*hir.ConstructorDecl); ok {
						firParams = c.ValueParameters
					}
					ktParams := collect(pc.ValueParameters(t))
					for i := 0; i < len(ktParams) && i < len(firParams); i++ {
						if ktParams[i].HasValOrVar(t) {
							declarations = append(declarations, b.parameterToFirProperty(ktParams[i], firParams[i]))
						}
					}
				}
				body, hasBody := classOrObject.Body(t)
				declarations = b.addDeclarations(declarations, body, hasBody, st.delegatedSuperType, delegatedSelfType, classOrObject)
				if hasBody {
					for _, dangling := range collect(body.DanglingModifierLists(t)) {
						declarations = append(declarations, b.buildErrorNonLocalDeclarationForDanglingModifierList(dangling))
					}
				}
				if classOrObject.HasModifier(t, syntax.DATA_KEYWORD) && st.primaryConstructor != 0 {
					// zippedParameters: val parameters zipped with all properties so far.
					var properties []sema.DeclId
					for _, d := range declarations {
						if _, ok := b.d(d).Kind.(*hir.PropertyDecl); ok {
							properties = append(properties, d)
						}
					}
					var valParams []ast.KtParameter
					for _, p := range collect(classOrObject.PrimaryConstructorParameters(t)) {
						if p.HasValOrVar(t) {
							valParams = append(valParams, p)
						}
					}
					var zipped []zippedParameter
					for i := 0; i < len(valParams) && i < len(properties); i++ {
						zipped = append(zipped, zippedParameter{valParams[i], properties[i]})
					}
					sourceNode := classOrObject.Node()
					if pc, ok := classOrObject.PrimaryConstructor(t); ok {
						sourceNode = pc.Node()
					}
					declarations = b.generateDataClassMembers(declarations, sourceNode, classKind, st.primaryConstructor, zipped)
				}
				if classOrObject.HasModifier(t, syntax.ENUM_KEYWORD) {
					declarations = b.generateEnumMembers(declarations, source, classId, classIsExpect, isLocal)
				}
				var companion sema.DeclId
				for _, d := range declarations {
					if c, ok := b.d(d).Kind.(*hir.ClassDecl); ok && !c.IsAnonymousObject && b.d(d).Modifiers.Has(hir.ModCompanion) {
						companion = d
						break
					}
				}
				contextParameters := b.addContextParameters(collect(classOrObject.ContextParameterLists(t)))
				b.setDecl(declId, hir.Decl{Source: source, Name: name, Modifiers: modifiers, Annotations: annotations, Kind: &hir.ClassDecl{
					ClassId: classId, ClassKind: classKind, TypeParameters: typeParameters, OuterTypeParameters: outerTypeParameters,
					ContextParameters: contextParameters, SuperTypes: st.superTypes, Declarations: declarations, Companion: companion,
					DelegateFields: st.delegateFields, IsLocal: isLocal,
				}})
			})
		})
	})
	return declId
}

type zippedParameter struct {
	parameter ast.KtParameter
	property  sema.DeclId
}

// toDelegatedSelfType is toDelegatedSelfType: the class type with its type parameters as
// arguments.
func (b *builder) toDelegatedSelfType(node syntax.NodeID, classId sema.ClassId, own []sema.DeclId, outer []hir.DeclRef) sema.TypeRefId {
	source := b.fake(node, sema.DClassSelfTypeRef)
	var args []sema.TypeRefId
	for _, p := range own {
		args = append(args, b.typeRef(sema.SourceNone, alloc(&b.slabs.TypeParameterTypeRef, hir.TypeParameterTypeRef{Param: hir.LocalRef(p)})))
	}
	for _, p := range outer {
		args = append(args, b.typeRef(sema.SourceNone, alloc(&b.slabs.TypeParameterTypeRef, hir.TypeParameterTypeRef{Param: p})))
	}
	return b.typeRef(source, alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: classId, Args: args}))
}

// addDeclarations is addDeclarations.
func (b *builder) addDeclarations(declarations []sema.DeclId, classBody ast.KtClassBody, ok bool, delegatedSuperType typeRefLoc, delegatedSelfType sema.TypeRefId, owner ast.KtClassOrObject) []sema.DeclId {
	t := b.t
	if !ok {
		return declarations
	}
	for _, element := range collect(classBody.DeclarationsAndCompanionBlocks(t)) {
		if block, ok := element.CompanionBlock(t); ok {
			old, oldHas := b.ctx.currentCompanionBlockOwner, b.ctx.hasCurrentCompanionBlockOwner
			b.ctx.currentCompanionBlockOwner, b.ctx.hasCurrentCompanionBlockOwner = b.ctx.containerDepth, true
			body, hasBody := block.Body(t)
			declarations = b.addDeclarations(declarations, body, hasBody, delegatedSuperType, delegatedSelfType, owner)
			if hasBody {
				for _, dangling := range collect(body.DanglingModifierLists(t)) {
					declarations = append(declarations, b.buildErrorNonLocalDeclarationForDanglingModifierList(dangling))
				}
			}
			b.ctx.currentCompanionBlockOwner, b.ctx.hasCurrentCompanionBlockOwner = old, oldHas
			continue
		}
		d, ok := element.Declaration(t)
		if !ok {
			continue
		}
		if t.Kind(d.Node()) == syntax.DESTRUCTURING_DECLARATION {
			declarations = b.addNonLocalDestructuringDeclaration(declarations, ast.KtDestructuringDeclaration(d.Node()))
			continue
		}
		if decl, ok := b.toFirDeclaration(d, delegatedSuperType, delegatedSelfType, owner); ok {
			declarations = append(declarations, decl)
		}
	}
	return declarations
}

// toFirDeclaration is KtDeclaration.toFirDeclaration.
func (b *builder) toFirDeclaration(declaration ast.KtDeclaration, delegatedSuperType typeRefLoc, delegatedSelfType sema.TypeRefId, owner ast.KtClassOrObject) (sema.DeclId, bool) {
	t := b.t
	switch t.Kind(declaration.Node()) {
	case syntax.SECONDARY_CONSTRUCTOR:
		c := ast.KtSecondaryConstructor(declaration.Node())
		delegated := delegatedSuperType
		if c.IsDelegatedCallToThis(t) {
			delegated = b.typeLoc(delegatedSelfType)
		}
		d := b.secondaryConstructorToFir(c, delegated, delegatedSelfType, owner)
		if b.isDirectlyInsideCompanionBlock() {
			b.d(d).Modifiers.Set(hir.ModInCompanionBlock)
		}
		return d, true
	case syntax.ENUM_ENTRY:
		var hasDefault bool
		if pc, ok := owner.PrimaryConstructor(t); ok {
			hasDefault = len(collect(pc.ValueParameters(t))) == 0
		} else {
			constructors := collect(owner.SecondaryConstructors(t))
			hasDefault = len(constructors) == 0
			for _, c := range constructors {
				if len(collect(c.ValueParameters(t))) == 0 {
					hasDefault = true
				}
			}
		}
		return b.toFirEnumEntry(ast.KtEnumEntry(declaration.Node()), delegatedSelfType, hasDefault), true
	case syntax.PROPERTY:
		return b.toFirProperty(ast.KtProperty(declaration.Node()), true), true
	case syntax.CLASS_INITIALIZER:
		d := b.buildAnonymousInitializer(ast.KtAnonymousInitializer(declaration.Node()))
		if b.isDirectlyInsideCompanionBlock() {
			b.d(d).Modifiers.Set(hir.ModInCompanionBlock)
		}
		return d, true
	}
	if f, ok := b.convertElement(declaration.Node()); ok && f.isDecl {
		return f.decl, true
	}
	// Non-declarations cannot be class members (FIR fails with a cast exception).
	return 0, false
}

type superTypeCallEntry struct {
	entry ast.KtSuperTypeCallEntry
	ref   typeRefLoc
}

// extractSuperTypeListEntriesTo is extractSuperTypeListEntriesTo (delegatedSelfTypeRef and
// delegatedEnumSuperTypeRef nil: none).
func (b *builder) extractSuperTypeListEntriesTo(classOrObject ast.KtClassOrObject, containerSource hir.Source, delegatedSelfTypeRef, delegatedEnumSuperTypeRef *typeRefLoc,
	classKind sema.ClassKind, containingClassIsExpectClass bool, containerModifiers hir.Modifiers, constructedClassId sema.ClassId) superTypes {
	t := b.t
	var superTypesList []sema.TypeRefId
	var superTypeCall ast.KtSuperTypeCallEntry
	hasSuperTypeCall := false
	var allSuperTypeCallEntries []superTypeCallEntry
	var delegatedSuperTypeRef *typeRefLoc
	var delegateFields []hir.DelegateField
	for index, entry := range collect(classOrObject.SuperTypeListEntries(t)) {
		switch t.Kind(entry.Node()) {
		case syntax.SUPER_TYPE_ENTRY:
			superTypesList = append(superTypesList, b.toFirOrErrorType(entry.TypeReference(t)))
		case syntax.SUPER_TYPE_CALL_ENTRY:
			callEntry := ast.KtSuperTypeCallEntry(entry.Node())
			r := b.toFirOrErrorType(callEntry.TypeReference(t))
			superTypesList = append(superTypesList, r)
			l := b.typeLoc(r)
			delegatedSuperTypeRef = &l
			superTypeCall, hasSuperTypeCall = callEntry, true
			allSuperTypeCallEntries = append(allSuperTypeCallEntries, superTypeCallEntry{callEntry, b.typeLoc(r)})
		case syntax.DELEGATED_SUPER_TYPE_ENTRY:
			delegated := ast.KtDelegatedSuperTypeEntry(entry.Node())
			r := b.toFirOrErrorType(delegated.TypeReference(t))
			superTypesList = append(superTypesList, r)
			field := b.buildFieldForSupertypeDelegate(delegated, r, len(delegateFields))
			delegateFields = append(delegateFields, hir.DelegateField{Index: uint32(index), Field: field})
		}
	}

	isClass := t.Kind(classOrObject.Node()) == syntax.CLASS
	if isClass && classKind == sema.KindEnumClass && !hasSuperTypeCall {
		// Enum<E> with the self type as argument.
		var args []sema.TypeRefId
		if delegatedSelfTypeRef != nil {
			args = []sema.TypeRefId{b.copyTypeRef(*delegatedSelfTypeRef, 0, false)}
		}
		r := b.typeRef(containerSource.WithKind(sema.DEnumSuperTypeRef), alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: b.builtins.enum, Args: args}))
		superTypesList = append(superTypesList, r)
		l := b.typeLoc(r)
		delegatedSuperTypeRef = &l
	} else if isClass && classKind == sema.KindAnnotationClass {
		superTypesList = append(superTypesList, b.implicitBuiltin(b.builtins.annotation))
		if delegatedSuperTypeRef == nil {
			l := b.typeLoc(b.implicitAnyType())
			delegatedSuperTypeRef = &l
		}
	}
	isKotlinAny := constructedClassId == b.builtins.any
	defaultSuperTypeClass := b.builtins.any
	if containerModifiers.Has(hir.ModError) {
		defaultSuperTypeClass = b.builtins.richError
	}
	var defaultDelegatedSuperTypeRef typeRefLoc
	switch {
	case classKind == sema.KindEnumEntry && isClass:
		if delegatedEnumSuperTypeRef != nil {
			defaultDelegatedSuperTypeRef = *delegatedEnumSuperTypeRef
		} else {
			defaultDelegatedSuperTypeRef = b.typeLoc(b.implicitAnyType())
		}
	case len(superTypesList) == 0 && !isKotlinAny:
		defaultDelegatedSuperTypeRef = b.typeLoc(b.implicitBuiltin(defaultSuperTypeClass))
	default:
		defaultDelegatedSuperTypeRef = b.typeLoc(b.implicitType())
	}
	if len(superTypesList) == 0 && !isKotlinAny {
		classIsKotlinNothing := constructedClassId == b.builtins.nothing
		r := b.implicitBuiltin(defaultSuperTypeClass)
		if !classIsKotlinNothing {
			superTypesList = append(superTypesList, r)
		}
		l := b.typeLoc(r)
		delegatedSuperTypeRef = &l
	}
	delegated := defaultDelegatedSuperTypeRef
	if delegatedSuperTypeRef != nil {
		delegated = *delegatedSuperTypeRef
	}

	shouldGenerateImplicitPrimaryConstructor := !classOrObject.HasSecondaryConstructors(t) && !containingClassIsExpectClass && !(isClass && classOrObject.IsInterface(t))
	primary, hasPrimary := classOrObject.PrimaryConstructor(t)
	hasPrimaryConstructor := hasPrimary || shouldGenerateImplicitPrimaryConstructor
	var declarations []sema.DeclId
	var primaryConstructor sema.DeclId
	if hasPrimaryConstructor || hasSuperTypeCall {
		// isImplicitlyActual
		isImplicitlyActual := containerModifiers.Has(hir.ModActual) && (containerModifiers.Has(hir.ModInline) || containerModifiers.Has(hir.ModValue) || classKind == sema.KindAnnotationClass)
		selfType := delegated
		if delegatedSelfTypeRef != nil {
			selfType = *delegatedSelfTypeRef
		}
		d := delegated
		c := b.primaryConstructorToFir(primary, hasPrimary, superTypeCall, hasSuperTypeCall, &d, selfType, classOrObject, allSuperTypeCallEntries,
			containingClassIsExpectClass, !hasPrimaryConstructor, isImplicitlyActual, isKotlinAny)
		declarations = append(declarations, c)
		primaryConstructor = c
	}
	for _, f := range delegateFields {
		declarations = append(declarations, f.Field)
	}
	return superTypes{superTypes: superTypesList, delegatedSuperType: delegated, declarations: declarations, delegateFields: delegateFields, primaryConstructor: primaryConstructor}
}

// buildFieldForSupertypeDelegate is buildFieldForSupertypeDelegate.
func (b *builder) buildFieldForSupertypeDelegate(entry ast.KtDelegatedSuperTypeEntry, typeRef sema.TypeRefId, fieldOrd int) sema.DeclId {
	t := b.t
	delegateSource := b.fake(entry.Node(), sema.DClassDelegationField)
	returnType := b.copyTypeRef(b.typeLoc(typeRef), sema.DClassDelegationField, true)
	var initializer hir.Code
	b.withContainer(false, func() {
		initializer = b.withBody(func() sema.ExprId {
			e, ok := entry.DelegateExpression(t)
			return b.toFirExpression(e.Node(), ok, "Should have delegate", entry.Node())
		})
	})
	modifiers := hir.ModPrivate | hir.ModFinal
	if b.ctx.inLocalContext {
		modifiers.Set(hir.ModLocal)
	}
	return b.decl(hir.Decl{Source: delegateSource, Name: sema.NewName("$$delegate_" + itoa(fieldOrd)), Origin: hir.OriginDelegateField,
		Modifiers: modifiers, Kind: &hir.FieldDecl{TypeRef: returnType, Initializer: initializer}})
}

// primaryConstructorToFir is KtPrimaryConstructor?.toFirConstructor.
func (b *builder) primaryConstructorToFir(constructor ast.KtPrimaryConstructor, hasConstructor bool, superTypeCall ast.KtSuperTypeCallEntry, hasSuperTypeCall bool,
	delegatedSuperTypeRef *typeRefLoc, delegatedSelfTypeRef typeRefLoc, owner ast.KtClassOrObject, allSuperTypeCallEntries []superTypeCallEntry,
	containingClassIsExpectClass, isErrorConstructor, isImplicitlyActual, isKotlinAny bool) sema.DeclId {
	t := b.t
	var declId sema.DeclId
	b.withContainer(false, func() {
		constructorSource := b.fake(owner.Node(), sema.DImplicitConstructor)
		if hasConstructor {
			constructorSource = b.src(constructor.Node())
		}
		generateDelegatedSuperCall := shouldGenerateDelegatedSuperCall(isKotlinAny, containingClassIsExpectClass, t.Kind(owner.Node()) == syntax.ENUM_ENTRY, len(allSuperTypeCallEntries) > 0)
		var delegatedCall *hir.Code
		if generateDelegatedSuperCall {
			c := b.withBody(func() sema.ExprId {
				if len(allSuperTypeCallEntries) <= 1 {
					r := delegatedSelfTypeRef
					if delegatedSuperTypeRef != nil {
						r = *delegatedSuperTypeRef
					}
					return b.buildDelegatedCall(superTypeCall, hasSuperTypeCall, r, constructorSource)
				}
				var calls []sema.ExprId
				for _, e := range allSuperTypeCallEntries {
					calls = append(calls, b.buildDelegatedCall(e.entry, true, e.ref, constructorSource))
				}
				return b.expr(sema.SourceNone, &hir.MultiDelegatedConstructorCall{Calls: calls})
			})
			delegatedCall = &c
		}
		var modifiers hir.Modifiers
		if hasConstructor {
			modifiers = b.mods(constructor.ModifierList(t))
		}
		modifiers &^= modalityBits
		modifiers.Set(hir.ModFinal)
		if modifiers&visibilityBits == 0 {
			modifiers |= constructorDefaultVisibility(t, owner)
		}
		if b.ctx.containerIsExpect {
			modifiers.Set(hir.ModExpect)
		}
		if isImplicitlyActual {
			modifiers.Set(hir.ModActual)
		}
		if owner.HasInnerModifier(t) {
			modifiers.Set(hir.ModInner)
		}
		returnType := delegatedSelfTypeRef.id
		if delegatedSelfTypeRef.key != b.key {
			returnType = b.copyTypeRef(delegatedSelfTypeRef, 0, false)
		}
		var contextParameters []sema.DeclId
		var annotations []sema.ExprId
		if hasConstructor {
			contextParameters = b.addContextParameters(collect(constructor.ContextParameterLists(t)))
			annotations = b.extractAnnotations(constructor.AnnotationEntries(t))
		}
		declId = b.reserveDecl()
		var valueParameters []sema.DeclId
		if hasConstructor {
			for _, p := range collect(constructor.ValueParameters(t)) {
				valueParameters = append(valueParameters, b.toFirValueParameter(p, 0, vpPrimaryConstructor, nil))
			}
		}
		b.setDecl(declId, hir.Decl{Source: constructorSource, Name: nInit, Modifiers: modifiers, Annotations: annotations, Kind: &hir.ConstructorDecl{
			IsPrimary: true, IsError: isErrorConstructor, ContextParameters: contextParameters, ValueParameters: valueParameters,
			ReturnType: returnType, DelegatedCall: delegatedCall, IsLocal: b.ctx.inLocalContext,
		}})
	})
	return declId
}

// buildDelegatedCall is buildDelegatedCall of toFirConstructor.
func (b *builder) buildDelegatedCall(entry ast.KtSuperTypeCallEntry, hasEntry bool, delegatedTypeRef typeRefLoc, constructorSource hir.Source) sema.ExprId {
	t := b.t
	constructedType := b.copyTypeRef(delegatedTypeRef, sema.DImplicitTypeRef, true)
	source := constructorSource.WithKind(sema.DDelegatingConstructorCall)
	if hasEntry {
		source = b.src(entry.Node())
	}
	calleeSource := source.WithKind(sema.DDelegatingConstructorCall)
	var arguments []hir.Argument
	if hasEntry {
		if c, ok := entry.CalleeExpression(t); ok {
			calleeSource = b.fake(c.Node(), sema.DDelegatingConstructorCall)
		}
		arguments = b.extractArguments((entry.ValueArguments(t)))
	}
	callee := hir.Reference{Kind: hir.RefSuper, SuperType: constructedType, Source: calleeSource}
	return b.expr(source, &hir.DelegatedConstructorCall{ConstructedType: constructedType, Callee: callee, CalleeSource: calleeSource, Arguments: arguments})
}

// secondaryConstructorToFir is KtSecondaryConstructor.toFirConstructor.
func (b *builder) secondaryConstructorToFir(constructor ast.KtSecondaryConstructor, delegatedTypeRef typeRefLoc, selfTypeRef sema.TypeRefId, owner ast.KtClassOrObject) sema.DeclId {
	t := b.t
	declId := b.reserveDecl()
	b.withContainer(false, func() {
		source := b.src(constructor.Node())
		modifiers := b.mods(constructor.ModifierList(t))
		modifiers &^= modalityBits
		modifiers.Set(hir.ModFinal)
		if modifiers&visibilityBits == 0 {
			modifiers |= constructorDefaultVisibility(t, owner)
		}
		isExpect := modifiers.Has(hir.ModExpect) || b.ctx.containerIsExpect
		if isExpect {
			modifiers.Set(hir.ModExpect)
		}
		if owner.HasInnerModifier(t) {
			modifiers.Set(hir.ModInner)
		}
		contextParameters := b.addContextParameters(collect(constructor.ContextParameterLists(t)))
		var delegatedCall *hir.Code
		if (!owner.HasModifier(t, syntax.EXTERNAL_KEYWORD) && !isExpect) || constructor.IsExplicitDelegationCall(t) {
			c := b.withBody(func() sema.ExprId { return b.convertConstructorDelegationCall(constructor, delegatedTypeRef) })
			delegatedCall = &c
		}
		b.ctx.firFunctionTargets = append(b.ctx.firFunctionTargets, functionTarget{decl: b.loc(declId)})
		annotations := b.extractAnnotations(constructor.AnnotationEntries(t))
		var valueParameters []sema.DeclId
		for _, p := range collect(constructor.ValueParameters(t)) {
			valueParameters = append(valueParameters, b.toFirValueParameter(p, 0, vpFunction, nil))
		}
		var body *hir.Code
		var contract *hir.ContractDescription
		b.withForcedLocalContext(func() { body, contract = b.buildFirBody(constructor.Node()) })
		b.ctx.firFunctionTargets = b.ctx.firFunctionTargets[:len(b.ctx.firFunctionTargets)-1]
		b.setDecl(declId, hir.Decl{Source: source, Name: nInit, Modifiers: modifiers, Annotations: annotations, Kind: &hir.ConstructorDecl{
			ContextParameters: contextParameters, ValueParameters: valueParameters, ReturnType: selfTypeRef,
			DelegatedCall: delegatedCall, Body: body, Contract: contract, IsLocal: b.ctx.inLocalContext,
		}})
	})
	return declId
}

// convertConstructorDelegationCall is KtConstructorDelegationCall.convert.
func (b *builder) convertConstructorDelegationCall(constructor ast.KtSecondaryConstructor, delegatedType typeRefLoc) sema.ExprId {
	t := b.t
	call, ok := constructor.DelegationCall(t)
	if !ok {
		// The parser always creates a (possibly empty) delegation call.
		source := b.fake(constructor.Node(), sema.DImplicitConstructor)
		constructedType := b.copyTypeRef(delegatedType, sema.DImplicitTypeRef, true)
		return b.expr(source, &hir.DelegatedConstructorCall{IsThis: true, ConstructedType: constructedType,
			Callee: hir.Reference{Kind: hir.RefThis, Source: source}, CalleeSource: source})
	}
	isThis := call.IsCallToThis(t)
	isImplicit := call.IsImplicit(t)
	source := b.src(call.Node())
	if isImplicit {
		source = b.fake(call.Node(), sema.DImplicitConstructor)
	}
	constructedType := b.copyTypeRef(delegatedType, sema.DImplicitTypeRef, true)
	calleeKind := sema.DDelegatingConstructorCall
	if isImplicit {
		calleeKind = sema.DImplicitConstructor
	}
	calleeSource := source.WithKind(calleeKind)
	if c, ok := call.CalleeExpression(t); ok {
		calleeSource = b.fake(c.Node(), calleeKind)
	}
	arguments := b.extractArguments((call.ValueArguments(t)))
	callee := hir.Reference{Kind: hir.RefSuper, SuperType: constructedType, Source: calleeSource}
	if isThis {
		callee = hir.Reference{Kind: hir.RefThis, Source: calleeSource}
	}
	return b.expr(source, &hir.DelegatedConstructorCall{IsThis: isThis, ConstructedType: constructedType, Callee: callee, CalleeSource: calleeSource, Arguments: arguments})
}

// toFirEnumEntry is KtEnumEntry.toFirEnumEntry.
func (b *builder) toFirEnumEntry(entry ast.KtEnumEntry, delegatedEnumSelfTypeRef sema.TypeRefId, ownerClassHasDefaultConstructor bool) sema.DeclId {
	t := b.t
	containingClassIsExpectClass := entry.HasExpectModifier(t) || b.ctx.containerIsExpect
	name := safeName(entry.Name(t))
	source := b.src(entry.Node())
	modifiers := hir.ModPublic | hir.ModFinal | hir.ModStatic
	if containingClassIsExpectClass {
		modifiers.Set(hir.ModExpect)
	}
	enumSelf := b.typeLoc(delegatedEnumSelfTypeRef)
	var d sema.DeclId
	b.withContainer(false, func() {
		_, hasInit := entry.InitializerList(t)
		_, hasBody := entry.Body(t)
		_, hasAnn := first(entry.AnnotationEntries(t))
		trivial := ownerClassHasDefaultConstructor && !hasInit && !hasAnn && !hasBody
		var annotations []sema.ExprId
		var initializer *hir.Code
		if !trivial {
			annotations = b.extractAnnotations(entry.AnnotationEntries(t))
			c := b.withBody(func() sema.ExprId {
				var e sema.ExprId
				b.withChildClassName(name, false, false, func() { e = b.enumEntryAnonymousObject(entry, enumSelf, containingClassIsExpectClass) })
				return e
			})
			initializer = &c
		}
		d = b.decl(hir.Decl{Source: source, Name: name, Modifiers: modifiers, Annotations: annotations,
			Kind: &hir.EnumEntryDecl{ReturnType: delegatedEnumSelfTypeRef, Initializer: initializer}})
	})
	return d
}

// enumEntryAnonymousObject is the anonymous object initializer of an enum entry.
func (b *builder) enumEntryAnonymousObject(entry ast.KtEnumEntry, enumSelf typeRefLoc, containingClassIsExpectClass bool) sema.ExprId {
	t := b.t
	enumEntrySource := b.fake(entry.Node(), sema.DEnumInitializer)
	anonymousId := sema.NewClassId(b.ctx.packageFqName, sema.FqRoot.Child(nAnonymous), true)
	declId := b.reserveDecl()
	delegatedEntrySelfType := b.typeRef(b.fake(entry.Node(), sema.DClassSelfTypeRef), alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: anonymousId}))
	dispatchLen := len(b.ctx.dispatchReceiverTypesStack)
	b.ctx.dispatchReceiverTypesStack = append(b.ctx.dispatchReceiverTypesStack, anonymousId)
	superType := b.copyTypeRef(enumSelf, 0, false)
	var superTypeCall ast.KtSuperTypeCallEntry
	hasSuperTypeCall := false
	if l, ok := entry.InitializerList(t); ok {
		for _, e := range collect(l.Initializers(t)) {
			if t.Kind(e.Node()) == syntax.SUPER_TYPE_CALL_ENTRY {
				superTypeCall, hasSuperTypeCall = ast.KtSuperTypeCallEntry(e.Node()), true
				break
			}
		}
	}
	// correctedEnumSelfTypeRef: the enum type with the source of the entry's callee type.
	corrected := b.copyTypeRef(enumSelf, 0, false)
	correctedSource := b.tr(delegatedEntrySelfType).Source
	if hasSuperTypeCall {
		if c, ok := superTypeCall.CalleeExpression(t); ok {
			if r, ok := c.TypeReference(t); ok {
				correctedSource = b.src(r.Node())
			}
		}
	}
	b.arena.TypeRefs[corrected.Idx()].Source = correctedSource
	correctedLoc := b.typeLoc(corrected)
	owner := ast.KtClassOrObject(entry.Node())
	constructor := b.primaryConstructorToFir(0, false, superTypeCall, hasSuperTypeCall, &correctedLoc, b.typeLoc(delegatedEntrySelfType), owner, nil,
		containingClassIsExpectClass, false, false, false)
	declarations := []sema.DeclId{constructor}
	b.withChildClassName(nAnonymous, false, true, func() {
		body, hasBody := entry.Body(t)
		declarations = b.addDeclarations(declarations, body, hasBody, correctedLoc, delegatedEntrySelfType, owner)
		if hasBody {
			for _, dangling := range collect(body.DanglingModifierLists(t)) {
				declarations = append(declarations, b.buildErrorNonLocalDeclarationForDanglingModifierList(dangling))
			}
		}
	})
	b.ctx.dispatchReceiverTypesStack = b.ctx.dispatchReceiverTypesStack[:dispatchLen]
	b.setDecl(declId, hir.Decl{Source: enumEntrySource, Name: nAnonymous, Modifiers: hir.ModLocal | hir.ModFinal, Kind: &hir.ClassDecl{
		IsAnonymousObject: true, ClassId: anonymousId, ClassKind: sema.KindEnumEntry, SuperTypes: []sema.TypeRefId{superType},
		Declarations: declarations, IsLocal: true,
	}})
	return b.expr(enumEntrySource, &hir.AnonymousObjectExpr{Decl: declId})
}

// visitObjectLiteralExpression is visitObjectLiteralExpression.
func (b *builder) visitObjectLiteralExpression(expression ast.KtObjectLiteralExpression) sema.ExprId {
	t := b.t
	source := b.src(expression.Node())
	objectDeclaration, ok := expression.ObjectDeclaration(t)
	if !ok {
		return b.errorExpr(source, hir.SyntaxDiagnostic("Object literal without declaration"))
	}
	object := ast.KtClassOrObject(objectDeclaration.Node())
	var result sema.ExprId
	b.withChildClassName(nAnonymous, false, true, func() {
		objectSource := b.src(objectDeclaration.Node())
		anonymousId := sema.NewClassId(b.ctx.packageFqName, sema.FqRoot.Child(nAnonymous), true)
		typeParameters := b.convertTypeParameters(object.TypeParameters(t))
		declId := b.reserveDecl()
		b.withCapturedTypeParameters(true, typeParameters, func() {
			outerTypeParameters := b.appendOuterTypeParameters(true)
			delegatedSelfType := b.toDelegatedSelfType(objectDeclaration.Node(), anonymousId, typeParameters, outerTypeParameters)
			b.ctx.dispatchReceiverTypesStack = append(b.ctx.dispatchReceiverTypesStack, anonymousId)
			annotations := b.extractAnnotations(object.AnnotationEntries(t))
			selfLoc := b.typeLoc(delegatedSelfType)
			st := b.extractSuperTypeListEntriesTo(object, objectSource, &selfLoc, nil, sema.KindClass, false, 0, anonymousId)
			declarations := st.declarations
			body, hasBody := object.Body(t)
			declarations = b.addDeclarations(declarations, body, hasBody, st.delegatedSuperType, delegatedSelfType, object)
			if hasBody {
				for _, dangling := range collect(body.DanglingModifierLists(t)) {
					declarations = append(declarations, b.buildErrorNonLocalDeclarationForDanglingModifierList(dangling))
				}
			}
			b.setDecl(declId, hir.Decl{Source: objectSource, Name: nAnonymous, Modifiers: hir.ModLocal | hir.ModFinal, Annotations: annotations, Kind: &hir.ClassDecl{
				IsAnonymousObject: true, ClassId: anonymousId, ClassKind: sema.KindClass, TypeParameters: typeParameters,
				OuterTypeParameters: outerTypeParameters, SuperTypes: st.superTypes, Declarations: declarations,
				DelegateFields: st.delegateFields, IsLocal: true,
			}})
		})
		result = b.expr(source, &hir.AnonymousObjectExpr{Decl: declId})
	})
	return result
}

// visitTypeAlias is visitTypeAlias.
func (b *builder) visitTypeAlias(typeAlias ast.KtTypeAlias) sema.DeclId {
	t := b.t
	isExpect := typeAlias.HasExpectModifier(t) || b.ctx.containerIsExpect
	name := safeName(typeAlias.Name(t))
	isCompanionBlockMember := b.isDirectlyInsideCompanionBlock()
	var d sema.DeclId
	b.withChildClassName(name, isExpect, false, func() {
		b.withContainer(false, func() {
			source := b.src(typeAlias.Node())
			isLocal := b.ctx.inLocalContext
			modifiers := b.mods(typeAlias.ModifierList(t))
			if isLocal {
				modifiers.Set(hir.ModLocal)
			}
			if isExpect {
				modifiers.Set(hir.ModExpect)
			}
			if isCompanionBlockMember {
				modifiers.Set(hir.ModInCompanionBlock)
			}
			expanded := b.toFirOrErrorType(typeAlias.TypeReference(t))
			annotations := b.extractAnnotations(typeAlias.AnnotationEntries(t))
			typeParameters := b.convertTypeParameters(typeAlias.TypeParameters(t))
			var outer []hir.DeclRef
			if modifiers.Has(hir.ModInner) || isLocal {
				outer = b.appendOuterTypeParameters(false)
			}
			d = b.decl(hir.Decl{Source: source, Name: name, Modifiers: modifiers, Annotations: annotations,
				Kind: &hir.TypeAliasDecl{TypeParameters: typeParameters, OuterTypeParameters: outer, Expanded: expanded, IsLocal: isLocal}})
		})
	})
	return d
}

// buildAnonymousInitializer is buildAnonymousInitializer.
func (b *builder) buildAnonymousInitializer(initializer ast.KtAnonymousInitializer) sema.DeclId {
	t := b.t
	var d sema.DeclId
	b.withContainer(false, func() {
		source := b.src(initializer.Node())
		body := b.withBody(func() sema.ExprId {
			var e sema.ExprId
			b.withForcedLocalContext(func() {
				bd, ok := initializer.Body(t)
				e = b.toFirBlock(bd.Node(), ok)
			})
			return e
		})
		annotations := b.extractAnnotations(initializer.AnnotationEntries(t))
		d = b.decl(hir.Decl{Source: source, Name: nInit, Annotations: annotations, Kind: &hir.AnonymousInitializerDecl{Body: &body}})
	})
	return d
}

// buildErrorNonLocalDeclarationForDanglingModifierList is
// buildErrorNonLocalDeclarationForDanglingModifierList.
func (b *builder) buildErrorNonLocalDeclarationForDanglingModifierList(modifierList ast.KtModifierList) sema.DeclId {
	t := b.t
	source := b.fake(modifierList.Node(), sema.DDanglingModifierList)
	var annotations []sema.ExprId
	var contextParameters []sema.DeclId
	b.withContainer(false, func() {
		annotations = b.convertAnnotationEntries(collect(modifierList.AnnotationEntries(t)))
		contextParameters = b.addContextParameters(collect(modifierList.ContextParameterLists(t)))
	})
	return b.decl(hir.Decl{Source: source, Name: nNoNameProvided, Annotations: annotations, Kind: &hir.DanglingModifierListDecl{ContextParameters: contextParameters}})
}

// ============================================================================ generated members

// generateDataClassMembers is DataClassMembersGenerator.generate().
func (b *builder) generateDataClassMembers(declarations []sema.DeclId, sourceNode syntax.NodeID, classKind sema.ClassKind, primaryConstructor sema.DeclId, zipped []zippedParameter) []sema.DeclId {
	if classKind == sema.KindObject {
		return declarations
	}
	t := b.t
	isLocal := false
	if c, ok := b.d(primaryConstructor).Kind.(*hir.ConstructorDecl); ok {
		isLocal = c.IsLocal
	}
	// generateComponentFunctions
	componentIndex := 1
	for _, z := range zipped {
		name := sema.NewName("component" + itoa(componentIndex))
		componentIndex++
		componentSource := b.fake(z.parameter.Node(), sema.DDataClassComponentFunction)
		p, ok := b.d(z.property).Kind.(*hir.PropertyDecl)
		if !ok {
			continue
		}
		visibility := b.d(z.property).Modifiers & visibilityBits
		returnType := b.copyTypeRef(b.typeLoc(p.ReturnType), sema.DDataClassComponentFunction, true)
		f := b.decl(hir.Decl{Source: componentSource, Name: name, Origin: hir.OriginDataClassMember, Modifiers: visibility | hir.ModFinal | hir.ModOperator,
			Kind: alloc(&b.slabs.FunctionDecl, hir.FunctionDecl{ReturnType: returnType, IsLocal: isLocal})})
		b.d(z.property).Kind.(*hir.PropertyDecl).ComponentFunction = f
		declarations = append(declarations, f)
	}
	// createDataClassCopyFunction
	copySource := b.fake(sourceNode, sema.DDataClassCopyFunction)
	var constructorReturn sema.TypeRefId
	if c, ok := b.d(primaryConstructor).Kind.(*hir.ConstructorDecl); ok {
		constructorReturn = c.ReturnType
	} else {
		constructorReturn = b.implicitType()
	}
	returnType := b.copyTypeRef(b.typeLoc(constructorReturn), sema.DDataClassCopyFunction, true)
	var valueParameters []sema.DeclId
	for _, z := range zipped {
		propertyName := b.d(z.property).Name
		parameterSource := b.fake(z.parameter.Node(), sema.DDataClassCopyFunctionParameter)
		p, ok := b.d(z.property).Kind.(*hir.PropertyDecl)
		if !ok {
			continue
		}
		typeRef := b.copyTypeRef(b.typeLoc(p.ReturnType), sema.DDataClassCopyFunctionParameter, true)
		propertyLoc := b.loc(z.property)
		defaultValue := b.withBody(func() sema.ExprId {
			return b.expr(parameterSource, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: hir.ResolvedRef(propertyName, b.declRef(propertyLoc), parameterSource)}))
		})
		var annotations []sema.ExprId
		for _, a := range b.extractAnnotations(z.parameter.AnnotationEntries(t)) {
			if target := b.useSiteTargetOf(a); target == hir.TargetNone || appliesToPrimaryConstructorParameter(target) {
				annotations = append(annotations, a)
			}
		}
		for _, a := range annotations {
			if c, ok := b.e(a).Kind.(*hir.AnnotationCall); ok {
				c.UseSiteTarget = hir.TargetNone
			}
		}
		valueParameters = append(valueParameters, b.decl(hir.Decl{Source: parameterSource, Name: propertyName, Origin: hir.OriginDataClassMember,
			Annotations: annotations, Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: typeRef, DefaultValue: &defaultValue, IsVararg: z.parameter.IsVarArg(t)})}))
	}
	cp := b.decl(hir.Decl{Source: copySource, Name: nCopy, Origin: hir.OriginDataClassMember, Modifiers: hir.ModFinal,
		Kind: alloc(&b.slabs.FunctionDecl, hir.FunctionDecl{ValueParameters: valueParameters, ReturnType: returnType, IsLocal: isLocal})})
	return append(declarations, cp)
}

// generateEnumMembers is generateValuesFunction, generateValueOfFunction,
// generateEntriesGetter.
func (b *builder) generateEnumMembers(declarations []sema.DeclId, classSource hir.Source, classId sema.ClassId, makeExpect, isLocal bool) []sema.DeclId {
	modifiers := hir.ModPublic | hir.ModFinal | hir.ModStatic
	if makeExpect {
		modifiers.Set(hir.ModExpect)
	}
	// values(): Array<E>
	element := b.typeRef(sema.SourceNone, alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: classId}))
	valuesReturn := b.typeRef(classSource.WithKind(sema.DEnumValuesFunctionReturnType), alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: b.builtins.array, Args: []sema.TypeRefId{element}}))
	valuesBody := b.withBody(func() sema.ExprId { return b.block(sema.SourceNone, nil) })
	declarations = append(declarations, b.decl(hir.Decl{Source: classSource.WithKind(sema.DEnumValuesFunction), Name: nValues, Modifiers: modifiers,
		Kind: alloc(&b.slabs.FunctionDecl, hir.FunctionDecl{ReturnType: valuesReturn, Body: &valuesBody, IsLocal: isLocal})}))
	// valueOf(value: String): E
	valueOfReturn := b.typeRef(classSource.WithKind(sema.DEnumValueOfFunctionReturnType), alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: classId}))
	stringType := b.typeRef(classSource.WithKind(sema.DEnumValueOfFunctionParameterType), alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: b.builtins.string}))
	parameter := b.decl(hir.Decl{Source: classSource.WithKind(sema.DEnumValueOfFunctionParameter), Name: nDefaultValueParameter,
		Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: stringType})})
	valueOfBody := b.withBody(func() sema.ExprId { return b.block(sema.SourceNone, nil) })
	declarations = append(declarations, b.decl(hir.Decl{Source: classSource.WithKind(sema.DEnumValueOfFunction), Name: nValueOf, Modifiers: modifiers,
		Kind: alloc(&b.slabs.FunctionDecl, hir.FunctionDecl{ValueParameters: []sema.DeclId{parameter}, ReturnType: valueOfReturn, Body: &valueOfBody, IsLocal: isLocal})}))
	// entries: EnumEntries<E>
	element = b.typeRef(sema.SourceNone, alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: classId}))
	entriesType := b.typeRef(classSource.WithKind(sema.DEnumEntriesPropertyReturnType), alloc(&b.slabs.GeneratedTypeRef, hir.GeneratedTypeRef{Class: b.builtins.enumEntries, Args: []sema.TypeRefId{element}}))
	getterType := b.copyTypeRef(b.typeLoc(entriesType), sema.DEnumEntriesPropertyGetterReturnType, true)
	getter := b.defaultGetter(classSource.WithKind(sema.DEnumEntriesPropertyGetter), getterType, hir.ModPublic|hir.ModFinal|hir.ModStatic, nil)
	property := localProperty(entriesType, nil, false)
	property.IsLocal = isLocal
	property.Getter = getter
	return append(declarations, b.decl(hir.Decl{Source: classSource.WithKind(sema.DEnumEntriesProperty), Name: nEntries, Modifiers: modifiers, Kind: property}))
}

// ============================================================================ functions

// visitNamedFunction is visitNamedFunction.
func (b *builder) visitNamedFunction(function ast.KtNamedFunction) fir {
	t := b.t
	isAnonymousFunction := function.IsAnonymous(t)
	isLocalFunction := function.IsLocal(t)
	isCompanionBlockMember := b.isDirectlyInsideCompanionBlock()
	declId := b.reserveDecl()
	var result fir
	b.withContainer(isLocalFunction, func() {
		var returnType sema.TypeRefId
		if function.HasBlockBody(t) {
			returnType = b.toFirOrUnitType(function.TypeReference(t))
		} else {
			returnType = b.toFirOrImplicitType(function.TypeReference(t))
		}
		var receiver *hir.ReceiverParameter
		if r, ok := function.ReceiverTypeReference(t); ok {
			receiver = b.createReceiverParameter(r)
		}
		name := safeName(function.Name(t))
		modifiers := b.mods(function.ModifierList(t))
		var label *hir.Label
		var labelName sema.Name
		if isAnonymousFunction {
			if l, ok := b.ctx.getLastLabel(function.Node()); ok {
				label, labelName = &l, l.Name
			} else if n := len(b.ctx.calleeNamesForLambda); n > 0 {
				labelName = b.ctx.calleeNamesForLambda[n-1]
			}
			if b.ctx.containerIsExpect {
				modifiers.Set(hir.ModExpect)
			}
		} else {
			if l, ok := b.ctx.getLastLabel(function.Node()); ok {
				labelName = l.Name
			} else if !name.IsSpecial() {
				labelName = name
			}
			if isLocalFunction {
				modifiers.Set(hir.ModLocal)
			}
			if b.ctx.containerIsExpect {
				modifiers.Set(hir.ModExpect)
			}
			if modifiers.Has(hir.ModCompanion) || isCompanionBlockMember {
				modifiers.Set(hir.ModStatic)
			}
		}
		source := b.src(function.Node())
		b.ctx.firFunctionTargets = append(b.ctx.firFunctionTargets, functionTarget{labelName: labelName, isAnonymous: isAnonymousFunction, decl: b.loc(declId)})
		annotations := b.extractAnnotations(function.AnnotationEntries(t))
		typeParameters := b.convertTypeParameters(function.TypeParameters(t))
		contextParameters := b.addContextParameters(collect(function.ContextParameterLists(t)))
		declarationKind := vpFunction
		if isAnonymousFunction {
			declarationKind = vpLambda
		}
		var valueParameters []sema.DeclId
		for _, p := range collect(function.ValueParameters(t)) {
			valueParameters = append(valueParameters, b.toFirValueParameter(p, 0, declarationKind, nil))
		}
		var body *hir.Code
		var contract *hir.ContractDescription
		b.withCapturedTypeParameters(true, typeParameters, func() {
			cl, ok := function.ContractDescription(t)
			outerContract := b.obtainContractDescription(cl, ok)
			var innerContract *hir.ContractDescription
			b.withForcedLocalContext(func() { body, innerContract = b.buildFirBody(function.Node()) })
			contract = outerContract
			if contract == nil {
				contract = innerContract
			}
		})
		b.ctx.firFunctionTargets = b.ctx.firFunctionTargets[:len(b.ctx.firFunctionTargets)-1]
		hasExpressionBody := body != nil && !function.HasBlockBody(t)
		var kind hir.DeclKind
		if isAnonymousFunction {
			kind = alloc(&b.slabs.AnonymousFunctionDecl, hir.AnonymousFunctionDecl{Label: label, Receiver: receiver, ContextParameters: contextParameters, ValueParameters: valueParameters,
				HasExplicitParameterList: true, ReturnType: returnType, TypeParameters: typeParameters, Body: body, HasExpressionBody: hasExpressionBody, Contract: contract})
		} else {
			kind = alloc(&b.slabs.FunctionDecl, hir.FunctionDecl{TypeParameters: typeParameters, Receiver: receiver, ContextParameters: contextParameters, ValueParameters: valueParameters,
				ReturnType: returnType, Body: body, HasExpressionBody: hasExpressionBody, IsLocal: b.ctx.inLocalContext, Contract: contract})
		}
		b.setDecl(declId, hir.Decl{Source: source, Name: name, Modifiers: modifiers, Annotations: annotations, Kind: kind})
		if isAnonymousFunction {
			result = firExpr(b.expr(source, alloc(&b.slabs.AnonymousFunctionExpr, hir.AnonymousFunctionExpr{Decl: declId})))
		} else {
			result = firDecl(declId)
		}
	})
	return result
}

// obtainContractDescription is obtainContractDescription: `contract [effects]`.
func (b *builder) obtainContractDescription(list ast.KtContractEffectList, ok bool) *hir.ContractDescription {
	t := b.t
	if !ok {
		return nil
	}
	c := &hir.ContractDescription{Source: b.src(list.Node())}
	for _, effect := range collect(list.ContractEffects(t)) {
		c.Effects = append(c.Effects, b.withBody(func() sema.ExprId {
			if e, ok := effect.Expression(t); ok {
				if f, ok := b.convertElement(e.Node()); ok && !f.isDecl {
					return f.expr
				}
			}
			return b.errorExpr(b.src(effect.Node()), hir.SyntaxDiagnostic("Incorrect contract effect"))
		}))
	}
	return c
}

// buildFirBody is KtDeclarationWithBody.buildFirBody() for functions, accessors and secondary
// constructors.
func (b *builder) buildFirBody(declaration syntax.NodeID) (*hir.Code, *hir.ContractDescription) {
	t := b.t
	var bodyExpression syntax.NodeID
	hasBodyExpr, hasBlockBody, hasContractEffectList, mayHaveContract := false, true, false, false
	switch t.Kind(declaration) {
	case syntax.FUN:
		f := ast.KtNamedFunction(declaration)
		e, ok := f.BodyExpression(t)
		bodyExpression, hasBodyExpr = e.Node(), ok
		hasBlockBody = f.HasBlockBody(t)
		_, hasContractEffectList = f.ContractDescription(t)
		mayHaveContract = f.MayHaveContract(t)
	case syntax.PROPERTY_ACCESSOR:
		a := ast.KtPropertyAccessor(declaration)
		e, ok := a.BodyExpression(t)
		bodyExpression, hasBodyExpr = e.Node(), ok
		hasBlockBody = a.HasBlockBody(t)
		_, hasContractEffectList = a.ContractDescription(t)
		mayHaveContract = a.MayHaveContract(t)
	case syntax.SECONDARY_CONSTRUCTOR:
		c := ast.KtSecondaryConstructor(declaration)
		e, ok := c.BodyExpression(t)
		bodyExpression, hasBodyExpr = e.Node(), ok
		_, hasContractEffectList = c.ContractDescription(t)
		mayHaveContract = c.MayHaveContract(t)
	}
	if !hasBodyExpr {
		return nil, nil
	}
	if !hasBlockBody {
		code := b.withBody(func() sema.ExprId {
			result := b.toFirExpression(bodyExpression, true, "Function has no body (but should)", declaration)
			ret := b.toReturn(result, b.e(result).Source, 0, false)
			return b.singleExpressionBlock(firExpr(ret))
		})
		return &code, nil
	}
	block, ok := ast.AsKtBlockExpression(t, bodyExpression)
	if !ok {
		return nil, nil
	}
	code := b.withBody(func() sema.ExprId { return b.visitBlockExpression(block) })
	var contract *hir.ContractDescription
	if !hasContractEffectList && mayHaveContract {
		hasDiag := true
		var diagnostic hir.DiagnosticKind
		switch {
		case !isCallTheFirstStatement(t, block.Node()):
			diagnostic = hir.DiagContractShouldBeFirstStatement
		case functionCallHasLabel(t, block.Node()):
			diagnostic = hir.DiagContractMayNotHaveLabel
		default:
			hasDiag = false
		}
		contract = b.processLegacyContractDescription(code, diagnostic, hasDiag)
	}
	return &code, contract
}

// processLegacyContractDescription is processLegacyContractDescription.
func (b *builder) processLegacyContractDescription(code hir.Code, diagnostic hir.DiagnosticKind, hasDiag bool) *hir.ContractDescription {
	arena := b.arenaOf(code.Body)
	blk, ok := arena.Expr(code.Root).Kind.(*hir.Block)
	if !ok || len(blk.Statements) == 0 || blk.Statements[0].IsDecl {
		return nil
	}
	first := blk.Statements[0].Expr
	if !isContractBlockFirCheck(arena, first) {
		return nil
	}
	return &hir.ContractDescription{IsLegacy: true, ContractCall: first, HasDiagnostic: hasDiag, Diagnostic: diagnostic}
}

// visitLambdaExpression is visitLambdaExpression.
func (b *builder) visitLambdaExpression(expression ast.KtLambdaExpression) sema.ExprId {
	t := b.t
	expressionSource := b.src(expression.Node())
	literal, ok := expression.FunctionLiteral(t)
	if !ok {
		return b.errorExpr(expressionSource, hir.SyntaxDiagnostic("Lambda has no function literal"))
	}
	literalSource := b.src(literal.Node())
	declId := b.reserveDecl()
	returnType := b.implicitType()
	receiverType := b.implicitType()
	receiver := &hir.ReceiverParameter{TypeRef: receiverType, Source: literalSource.WithKind(sema.DReceiverFromType)}
	var destructuringVariables []hir.Stmt
	var valueParameters []sema.DeclId
	for _, valueParameter := range collect(literal.ValueParameters(t)) {
		if multi, ok := valueParameter.DestructuringDeclaration(t); ok {
			typeRef := bType(b, valueParameter)
			multiParameter := b.decl(hir.Decl{Source: b.src(valueParameter.Node()), Name: nDestruct, Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: typeRef})})
			destructuringVariables = b.addDestructuringVariables(destructuringVariables, multi, b.loc(multiParameter), false, true, false, false)
			valueParameters = append(valueParameters, multiParameter)
		} else {
			typeRef := bType(b, valueParameter)
			valueParameters = append(valueParameters, b.toFirValueParameter(valueParameter, typeRef, vpLambda, nil))
		}
	}
	var label *hir.Label
	if l, ok := b.ctx.getLastLabel(expression.Node()); ok {
		label = &l
	} else if n := len(b.ctx.calleeNamesForLambda); n > 0 && b.ctx.calleeNamesForLambda[n-1] != 0 {
		label = &hir.Label{Name: b.ctx.calleeNamesForLambda[n-1], Source: expressionSource.WithKind(sema.DGeneratedLambdaLabel)}
	}
	var labelName sema.Name
	if label != nil {
		labelName = label.Name
	}
	target := functionTarget{labelName: labelName, isLambda: true, isAnonymous: true, decl: b.loc(declId)}
	b.ctx.firFunctionTargets = append(b.ctx.firFunctionTargets, target)
	ktBody, hasBody := literal.BodyExpression(t)
	body := b.withBody(func() sema.ExprId {
		var e sema.ExprId
		b.withForcedLocalContext(func() {
			if !hasBody {
				errExpr := b.errorExpr(literalSource, hir.SyntaxDiagnostic("Lambda has no body"))
				ret := b.toReturn(errExpr, b.e(errExpr).Source, 0, false)
				e = b.singleExpressionBlock(firExpr(ret))
				return
			}
			source, statements := b.configureBlockWithoutBuilding(ktBody, sema.DLambdaDestructuringBlock, len(destructuringVariables) > 0)
			if len(statements) == 0 {
				unit := b.unitExpression(expressionSource.WithKind(sema.DImplicitUnitForEmptyLambda))
				ret := b.expr(expressionSource.WithKind(sema.DImplicitReturnFromExpressionBody), alloc(&b.slabs.Return, hir.Return{Target: b.functionTargetRef(target), Result: unit}))
				statements = append(statements, hir.ExprStmt(ret))
			}
			bodyBlock := b.block(source, statements)
			if len(destructuringVariables) == 0 {
				e = bodyBlock
				return
			}
			outer := append(append([]hir.Stmt(nil), destructuringVariables...), hir.ExprStmt(bodyBlock))
			e = b.block(source.RealElement(), outer)
		})
		return e
	})
	b.ctx.firFunctionTargets = b.ctx.firFunctionTargets[:len(b.ctx.firFunctionTargets)-1]
	_, hasExplicitParameterList := literal.Arrow(t)
	b.setDecl(declId, hir.Decl{Source: literalSource, Name: nAnonymous, Kind: alloc(&b.slabs.AnonymousFunctionDecl, hir.AnonymousFunctionDecl{
		IsLambda: true, Label: label, Receiver: receiver, ValueParameters: valueParameters, HasExplicitParameterList: hasExplicitParameterList,
		ReturnType: returnType, Body: &body, IsTrailingLambdaOnNewLine: isTrailingLambdaOnNewLine(t, expression.Node()),
	})})
	return b.expr(expressionSource, alloc(&b.slabs.AnonymousFunctionExpr, hir.AnonymousFunctionExpr{Decl: declId}))
}

// createReceiverParameter is createReceiverParameter: receiver-targeted annotations move from
// the type to the receiver.
func (b *builder) createReceiverParameter(typeReference ast.KtTypeReference) *hir.ReceiverParameter {
	var typeRef sema.TypeRefId
	b.withContainer(false, func() { typeRef = b.toFirType(typeReference) })
	source := b.tr(typeRef).Source.WithKind(sema.DReceiverFromType)
	all := append([]sema.ExprId(nil), b.tr(typeRef).Annotations...)
	annotations := b.filterUseSiteTarget(all, hir.TargetReceiver)
	var remaining []sema.ExprId
	for _, a := range all {
		if b.useSiteTargetOf(a) != hir.TargetReceiver {
			remaining = append(remaining, a)
		}
	}
	b.arena.TypeRefs[typeRef.Idx()].Annotations = remaining
	return &hir.ReceiverParameter{TypeRef: typeRef, Source: source, Annotations: annotations}
}

// ============================================================================ parameters

// convertValueParameterName is convertValueParameterName.
func (b *builder) convertValueParameterName(parameter ast.KtParameter, declaration valueParameterDeclaration) sema.Name {
	t := b.t
	safe := safeName(parameter.Name(t))
	switch declaration {
	case vpLambda:
		if i, ok := parameter.NameIdentifier(t); ok && t.Str(i) == "_" {
			return nUnderscoreForUnusedVar
		}
	case vpCatch, vpContextParameter:
		if safe.String() == "_" {
			return nUnderscoreForUnusedVar
		}
	}
	return safe
}

// toFirValueParameter is KtParameter.toFirValueParameter (defaultTypeRef 0: none).
func (b *builder) toFirValueParameter(parameter ast.KtParameter, defaultTypeRef sema.TypeRefId, declaration valueParameterDeclaration, additionalAnnotations []sema.ExprId) sema.DeclId {
	t := b.t
	name := b.convertValueParameterName(parameter, declaration)
	parameterSource := b.src(parameter.Node())
	isVararg := parameter.IsVarArg(t)
	var typeRef sema.TypeRefId
	var annotations []sema.ExprId
	b.withContainer(!declaration.isAnnotationOwner(), func() {
		if r, ok := parameter.TypeReference(t); ok {
			typeRef = b.toFirType(r)
		} else if defaultTypeRef != 0 {
			typeRef = defaultTypeRef
		} else if declaration.shouldExplicitParameterTypeBePresent() {
			typeRef = b.createNoTypeForParameterTypeRef(parameterSource)
		} else {
			typeRef = b.implicitType()
		}
		isFromPrimaryConstructor := declaration == vpPrimaryConstructor
		for _, a := range b.extractAnnotations(parameter.AnnotationEntries(t)) {
			if target := b.useSiteTargetOf(a); !isFromPrimaryConstructor || target == hir.TargetNone || appliesToPrimaryConstructorParameter(target) {
				annotations = append(annotations, a)
			}
		}
	})
	var defaultValue *hir.Code
	if parameter.HasDefaultValue(t) {
		var c hir.Code
		if declaration == vpContextParameter {
			source := b.fake(parameter.Node(), sema.DContextParameterDefaultValue)
			c = b.withBody(func() sema.ExprId {
				return b.errorExpr(source, hir.NewDiagnostic(hir.DiagContextParameterWithDefaultValue, "Context parameters cannot have default values"))
			})
		} else {
			def, ok := parameter.DefaultValue(t)
			c = b.withBody(func() sema.ExprId {
				return b.toFirExpression(def.Node(), ok, "Should have default value", parameter.Node())
			})
		}
		defaultValue = &c
	}
	annotations = append(annotations, additionalAnnotations...)
	modifiers := b.mods(parameter.ModifierList(t)) & (hir.ModVararg | hir.ModCrossinline | hir.ModNoinline)
	kind := hir.ParamRegular
	if declaration == vpContextParameter {
		kind = hir.ParamContextParameter
	}
	vp := alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: typeRef, DefaultValue: defaultValue, IsVararg: isVararg,
		IsCrossinline: parameter.HasModifier(t, syntax.CROSSINLINE_KEYWORD), IsNoinline: parameter.HasModifier(t, syntax.NOINLINE_KEYWORD), Kind: kind})
	if declaration == vpPrimaryConstructor && parameter.HasValOrVar(t) {
		vp.HasValOrVar, vp.IsVar = true, parameter.IsMutable(t)
	}
	return b.decl(hir.Decl{Source: parameterSource, Name: name, Modifiers: modifiers, Annotations: annotations, Kind: vp})
}

// addContextParameters is addContextParameters.
func (b *builder) addContextParameters(lists []ast.KtContextParameterList) []sema.DeclId {
	t := b.t
	var out []sema.DeclId
	for _, list := range lists {
		for _, parameter := range collect(list.ContextParameters(t)) {
			out = append(out, b.toFirValueParameter(parameter, 0, vpContextParameter, nil))
		}
		for _, receiver := range collect(list.ContextReceivers(t)) {
			source := b.src(receiver.Node())
			name := nUnderscoreForUnusedVar
			if l, ok := receiver.LabelName(t); ok {
				name = sema.Identifier(l)
			} else if r, ok := receiver.TypeReference(t); ok {
				if l, ok := r.NameForReceiverLabel(t); ok {
					name = sema.Identifier(l)
				}
			}
			var typeRef sema.TypeRefId
			b.withContainer(false, func() { typeRef = b.toFirOrErrorType(receiver.TypeReference(t)) })
			out = append(out, b.decl(hir.Decl{Source: source, Name: name, Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: typeRef, Kind: hir.ParamLegacyContextReceiver})}))
		}
	}
	return out
}

func (b *builder) filterTargets(annotations []sema.ExprId, keep func(hir.AnnotationUseSiteTarget) bool) []sema.ExprId {
	var out []sema.ExprId
	for _, a := range annotations {
		if keep(b.useSiteTargetOf(a)) {
			out = append(out, a)
		}
	}
	return out
}

func isFieldTarget(t hir.AnnotationUseSiteTarget) bool {
	return t == hir.TargetField || t == hir.TargetPropertyDelegateField
}

// parameterToFirProperty is KtParameter.toFirProperty(firParameter): the property of a
// val/var constructor parameter.
func (b *builder) parameterToFirProperty(parameter ast.KtParameter, firParameter sema.DeclId) sema.DeclId {
	t := b.t
	modifiers := b.mods(parameter.ModifierList(t)) &^ (hir.ModVararg | hir.ModCrossinline | hir.ModNoinline)
	if b.ctx.containerIsExpect {
		modifiers.Set(hir.ModExpect)
	}
	propertyName := safeName(parameter.Name(t))
	isMutable := parameter.IsMutable(t)
	var d sema.DeclId
	b.withContainer(false, func() {
		propertySource := b.fake(parameter.Node(), sema.DPropertyFromParameter)
		parameterAnnotations := b.extractAnnotations(parameter.AnnotationEntries(t))
		var parameterType sema.TypeRefId
		if p, ok := b.d(firParameter).Kind.(*hir.ValueParameterDecl); ok {
			parameterType = p.TypeRef
		} else {
			parameterType = b.implicitType()
		}
		returnType := b.copyTypeRef(b.typeLoc(parameterType), sema.DPropertyFromParameter, true)
		parameterLoc := b.loc(firParameter)
		parameterName := b.d(firParameter).Name
		initializer := b.withBody(func() sema.ExprId {
			return b.expr(propertySource, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: hir.ResolvedRef(parameterName, b.declRef(parameterLoc), propertySource)}))
		})
		fieldAnnotations := b.filterTargets(parameterAnnotations, isFieldTarget)
		backingType := b.copyTypeRef(b.typeLoc(returnType), sema.DDefaultAccessorBackingField, true)
		backingField := b.decl(hir.Decl{Source: propertySource.WithKind(sema.DDefaultAccessorBackingField), Name: nBackingField,
			Modifiers: modifiers &^ hir.ModLateinit, Annotations: fieldAnnotations,
			Kind: alloc(&b.slabs.BackingFieldDecl, hir.BackingFieldDecl{TypeRef: backingType, IsVar: isMutable, IsDefault: true})})
		accessorModifiers := modifiers & (visibilityBits | modalityBits | hir.ModInline)
		getterType := b.copyTypeRef(b.typeLoc(returnType), sema.DDefaultAccessorGetter, true)
		getterAnnotations := b.filterUseSiteTarget(parameterAnnotations, hir.TargetPropertyGetter)
		getter := b.defaultGetter(propertySource.WithKind(sema.DDefaultAccessorGetter), getterType, accessorModifiers, getterAnnotations)
		var setter sema.DeclId
		if isMutable {
			setterType := b.copyTypeRef(b.typeLoc(returnType), sema.DDefaultAccessorSetter, true)
			paramAnnotations := b.filterUseSiteTarget(parameterAnnotations, hir.TargetSetterParameter)
			setterAnnotations := b.filterUseSiteTarget(parameterAnnotations, hir.TargetPropertySetter)
			setter = b.defaultSetter(propertySource.WithKind(sema.DDefaultAccessorSetter), setterType, 0, accessorModifiers, setterAnnotations, paramAnnotations)
		}
		annotations := b.filterTargets(parameterAnnotations, func(target hir.AnnotationUseSiteTarget) bool {
			return target == hir.TargetNone || target == hir.TargetProperty || target == hir.TargetAll ||
				(!isMutable && (target == hir.TargetSetterParameter || target == hir.TargetPropertySetter))
		})
		property := localProperty(returnType, &initializer, isMutable)
		property.IsLocal = b.ctx.inLocalContext
		property.Getter, property.Setter, property.BackingField, property.FromParameter = getter, setter, backingField, firParameter
		d = b.decl(hir.Decl{Source: propertySource, Name: propertyName, Modifiers: modifiers, Annotations: annotations, Kind: property})
	})
	return d
}

// ============================================================================ properties

func (b *builder) visitProperty(property ast.KtProperty) sema.DeclId {
	return b.toFirProperty(property, false)
}

// toInitializerExpression is KtDeclarationWithInitializer.toInitializerExpression().
func (b *builder) toInitializerExpression(initializer ast.KtExpression, ok bool, owner syntax.NodeID) *hir.Code {
	if !ok {
		return nil
	}
	b.ctx.calleeNamesForLambda = append(b.ctx.calleeNamesForLambda, 0)
	code := b.withBody(func() sema.ExprId {
		var e sema.ExprId
		b.withForcedLocalContext(func() { e = b.toFirExpression(initializer.Node(), true, "Should have initializer", owner) })
		return e
	})
	b.ctx.calleeNamesForLambda = b.ctx.calleeNamesForLambda[:len(b.ctx.calleeNamesForLambda)-1]
	return &code
}

// toFirProperty is KtProperty.toFirProperty.
func (b *builder) toFirProperty(property ast.KtProperty, hasOwnerClass bool) sema.DeclId {
	t := b.t
	isLocal := property.IsLocal(t)
	propertyName := safeName(property.Name(t))
	if isLocal && property.IsSingleUnderscore(t) {
		propertyName = nUnderscoreForUnusedVar
	}
	isCompanionBlockMember := b.isDirectlyInsideCompanionBlock()
	isStatic := property.HasModifier(t, syntax.COMPANION_KEYWORD) || isCompanionBlockMember
	declId := b.reserveDecl()
	b.d(declId).Name = propertyName
	b.withContainer(isLocal, func() {
		propertyType := b.toFirOrImplicitType(property.TypeReference(t))
		isVar := property.IsVar(t)
		init, hasInit := property.Initializer(t)
		propertyInitializer := b.toInitializerExpression(init, hasInit, property.Node())
		propertySource := b.src(property.Node())
		var receiver *hir.ReceiverParameter
		if r, ok := property.ReceiverTypeReference(t); ok {
			receiver = b.createReceiverParameter(r)
		}
		propertyAnnotations := b.extractAnnotations(property.AnnotationEntries(t))
		modifiers := b.mods(property.ModifierList(t))
		f := localProperty(propertyType, propertyInitializer, isVar)
		f.Receiver = receiver
		// KtProperty.isLocal also holds outside a local context: a val of a block in a class
		// header (a delegation expression, a super constructor argument).
		f.IsLocal = b.ctx.inLocalContext || isLocal
		thisLoc := b.loc(declId)
		var delegate *hir.Code
		publish := func() { cp := *f; b.d(declId).Kind = &cp }
		if isLocal {
			f.TypeParameters = b.convertTypeParameters(property.TypeParameters(t))
			fd, ok := property.FieldDeclaration(t)
			f.BackingField = b.toFirBackingField(fd, ok, property, propertyType, nil, false)
			modifiers &= hir.ModLateinit
			modifiers.Set(hir.ModLocal)
			modifiers.Set(hir.ModFinal)
			publish()
			if property.HasDelegate(t) {
				de, hasDe := property.DelegateExpression(t)
				code := b.withBody(func() sema.ExprId {
					expression := b.toFirExpression(de.Node(), hasDe, "Incorrect delegate expression", property.Node())
					source := sema.SourceNone
					if s := b.e(expression).Source; !s.Src.IsNone() {
						source = s.WithKind(sema.DWrappedDelegate)
					} else if d, ok := property.Delegate(t); ok {
						source = b.fake(d.Node(), sema.DWrappedDelegate)
					}
					return b.buildWrappedDelegate(expression, source, thisLoc, false, false)
				})
				delegate = &code
			}
		} else {
			f.TypeParameters = b.convertTypeParameters(property.TypeParameters(t))
			b.withCapturedTypeParameters(true, f.TypeParameters, func() {
				fieldAnnotations := b.filterTargets(propertyAnnotations, isFieldTarget)
				fd, ok := property.FieldDeclaration(t)
				f.BackingField = b.toFirBackingField(fd, ok, property, propertyType, fieldAnnotations, isStatic)
				getterAnnotations := b.filterUseSiteTarget(propertyAnnotations, hir.TargetPropertyGetter)
				g, hasG := property.Getter(t)
				f.Getter = b.toFirPropertyAccessor(g, hasG, property, propertyType, true, getterAnnotations, nil, isCompanionBlockMember)
				setterAnnotations := b.filterUseSiteTarget(propertyAnnotations, hir.TargetPropertySetter)
				setterParameterAnnotations := b.filterUseSiteTarget(propertyAnnotations, hir.TargetSetterParameter)
				s, hasS := property.Setter(t)
				f.Setter = b.toFirPropertyAccessor(s, hasS, property, propertyType, false, setterAnnotations, setterParameterAnnotations, isCompanionBlockMember)
				if b.ctx.containerIsExpect {
					modifiers.Set(hir.ModExpect)
				}
				if isStatic {
					modifiers.Set(hir.ModStatic)
				}
				publish()
				if property.HasDelegate(t) {
					ktDelegate, hasDelegate := property.Delegate(t)
					var delegateExpression ast.KtExpression
					hasDE := false
					if hasDelegate {
						delegateExpression, hasDE = ktDelegate.Expression(t)
					}
					var wrappedSource hir.Source
					switch {
					case hasDE:
						wrappedSource = b.fake(delegateExpression.Node(), sema.DWrappedDelegate)
					case hasDelegate:
						wrappedSource = b.fake(ktDelegate.Node(), sema.DWrappedDelegate)
					default:
						wrappedSource = b.fake(property.Node(), sema.DWrappedDelegate)
					}
					_, hasDispatch := b.currentDispatchReceiverType()
					owner := hasOwnerClass && !isStatic && hasDispatch
					_, hasRecv := property.ReceiverTypeReference(t)
					isExtension := hasRecv && !isStatic
					code := b.withBody(func() sema.ExprId {
						expression := b.toFirExpression(delegateExpression.Node(), hasDE, "Should have delegate", property.Node())
						return b.buildWrappedDelegate(expression, wrappedSource, thisLoc, owner, isExtension)
					})
					delegate = &code
					b.generateAccessorsByDelegate(f, code, thisLoc, owner, isExtension, propertySource)
				}
			})
		}
		if isLocal && delegate != nil {
			b.generateAccessorsByDelegate(f, *delegate, thisLoc, false, false, propertySource)
		}
		f.Delegate = delegate
		annotations := propertyAnnotations
		if !isLocal {
			// filterStandalonePropertyRelevantAnnotations(isVar)
			annotations = b.filterTargets(propertyAnnotations, func(target hir.AnnotationUseSiteTarget) bool {
				return target != hir.TargetField && target != hir.TargetPropertyDelegateField && target != hir.TargetPropertyGetter &&
					(!isVar || (target != hir.TargetSetterParameter && target != hir.TargetPropertySetter))
			})
		}
		f.ContextParameters = b.addContextParameters(collect(property.ContextParameterLists(t)))
		b.setDecl(declId, hir.Decl{Source: propertySource, Name: propertyName, Modifiers: modifiers, Annotations: annotations, Kind: f})
	})
	return declId
}

// buildWrappedDelegate is the WrappedDelegate expression with its provideDelegate call (the
// delegate part of generateAccessorsByDelegate).
func (b *builder) buildWrappedDelegate(expression sema.ExprId, source hir.Source, property declLoc, owner, isExtension bool) sema.ExprId {
	delegateCallSource := source.WithKind(sema.DDelegatedPropertyDelegateExpression)
	thisRef := b.delegateThisRef(delegateCallSource, property, owner, false, true)
	propertyRef := b.delegatePropertyRef(delegateCallSource, property)
	arguments := []hir.Argument{positional(delegateCallSource, thisRef), positional(delegateCallSource, propertyRef)}
	provide := b.call(delegateCallSource, hir.NamedRef(nProvideDelegate, delegateCallSource), expression, arguments, hir.OriginOperator)
	return b.expr(source, &hir.WrappedDelegate{Expression: expression, ProvideDelegateCall: provide})
}

// delegateThisRef is thisRef of generateAccessorsByDelegate.
func (b *builder) delegateThisRef(source hir.Source, property declLoc, owner, isExtension, forDispatchReceiver bool) sema.ExprId {
	if isExtension && !forDispatchReceiver {
		r := hir.Reference{Kind: hir.RefImplicitThis, ImplicitThis: hir.ImplicitThisTarget{Property: b.declRef(property)}}
		return b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: r}))
	}
	if owner {
		if class, ok := b.currentDispatchReceiverType(); ok {
			r := hir.Reference{Kind: hir.RefImplicitThis, ImplicitThis: hir.ImplicitThisTarget{IsClass: true, Class: class}}
			return b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: r}))
		}
	}
	return b.literal(sema.SourceNone, hir.LitNull, hir.LiteralValue{Kind: hir.ValNull})
}

// delegatePropertyRef is propertyRef of generateAccessorsByDelegate.
func (b *builder) delegatePropertyRef(source hir.Source, property declLoc) sema.ExprId {
	name := b.declName(property)
	target := b.declRef(property)
	var typeParameters []sema.DeclId
	if p, ok := b.arenaDecl(property).Kind.(*hir.PropertyDecl); ok {
		typeParameters = append(typeParameters, p.TypeParameters...)
	}
	var typeArguments []hir.TypeProjectionRef
	for _, tp := range typeParameters {
		r := b.declRef(declLoc{property.key, tp})
		tr := b.typeRef(source, alloc(&b.slabs.TypeParameterTypeRef, hir.TypeParameterTypeRef{Param: r}))
		typeArguments = append(typeArguments, hir.TypeProjectionRef{Kind: hir.ProjInvariant, TypeRef: tr, Source: source})
	}
	return b.expr(source, &hir.CallableReference{Callee: hir.ResolvedRef(name, target, source), TypeArguments: typeArguments})
}

// generateAccessorsByDelegate is generateAccessorsByDelegate (accessor part).
func (b *builder) generateAccessorsByDelegate(f *hir.PropertyDecl, delegate hir.Code, property declLoc, owner, isExtension bool, explicitDeclarationSource hir.Source) {
	delegateSource := b.arenaOf(delegate.Body).Expr(delegate.Root).Source
	isVar := f.IsVar
	// As the Rust builder: the property declaration's modifiers, which are only set once the
	// property is complete (so the inline bit is never seen here). Open question: upstream
	// reads the property status (GO_REWRITE.md, HIR open items).
	inlineBit := hir.Modifiers(0)
	if b.d(property.id).Modifiers.Has(hir.ModInline) {
		inlineBit = hir.ModInline
	}
	isDefaultAccessor := func(id sema.DeclId) bool {
		a, ok := b.d(id).Kind.(*hir.AccessorDecl)
		return !ok || a.IsDefault
	}
	if f.Getter == 0 || isDefaultAccessor(f.Getter) {
		existing := f.Getter
		var annotations []sema.ExprId
		status := inlineBit
		getterSource := explicitDeclarationSource.WithKind(sema.DDelegatedPropertyGetter)
		if existing != 0 {
			d := b.d(existing)
			if d.Source.IsReal() {
				getterSource = d.Source
			}
			annotations, status = append([]sema.ExprId(nil), d.Annotations...), d.Modifiers
		}
		id := existing
		if id == 0 {
			id = b.reserveDecl()
		}
		accessorLoc := b.loc(id)
		bodyFakeSource := delegateSource.WithKind(sema.DDelegatedPropertyGetter)
		body := b.withBody(func() sema.ExprId {
			delegateAccess := b.delegateFieldAccess(bodyFakeSource, property)
			thisRef := b.delegateThisRef(bodyFakeSource, property, owner, isExtension, false)
			propertyRef := b.delegatePropertyRef(bodyFakeSource, property)
			call := b.call(bodyFakeSource, hir.NamedRef(nGetValue, bodyFakeSource), delegateAccess,
				[]hir.Argument{positional(bodyFakeSource, thisRef), positional(bodyFakeSource, propertyRef)}, hir.OriginOperator)
			ret := b.expr(bodyFakeSource, alloc(&b.slabs.Return, hir.Return{Target: hir.ReturnTarget{Kind: hir.ReturnFunction, Function: b.declRef(accessorLoc)}, Result: call}))
			return b.singleExpressionBlock(firExpr(ret))
		})
		returnType := b.implicitType()
		modifiers := (status & (visibilityBits | hir.ModInline | hir.ModStatic)) | hir.ModFinal
		b.setDecl(id, hir.Decl{Source: getterSource, Name: sema.NewName("<get>"), Modifiers: modifiers, Annotations: annotations,
			Kind: alloc(&b.slabs.AccessorDecl, hir.AccessorDecl{IsGetter: true, ReturnType: returnType, Body: &body})})
		f.Getter = id
	}
	if isVar && (f.Setter == 0 || isDefaultAccessor(f.Setter)) {
		existing := f.Setter
		var annotations, parameterAnnotations []sema.ExprId
		status := inlineBit
		setterSource := explicitDeclarationSource.WithKind(sema.DDelegatedPropertySetter)
		if existing != 0 {
			d := b.d(existing)
			if d.Source.IsReal() {
				setterSource = d.Source
			}
			if a, ok := d.Kind.(*hir.AccessorDecl); ok && len(a.ValueParameters) > 0 {
				parameterAnnotations = append(parameterAnnotations, b.d(a.ValueParameters[0]).Annotations...)
			}
			annotations, status = append([]sema.ExprId(nil), d.Annotations...), d.Modifiers
		}
		id := existing
		if id == 0 {
			id = b.reserveDecl()
		}
		accessorLoc := b.loc(id)
		parameterType := b.implicitType()
		parameter := b.decl(hir.Decl{Source: setterSource.WithKind(sema.DDelegatedPropertySetterValueParameter), Name: nImplicitSetParameter,
			Annotations: parameterAnnotations, Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: parameterType})})
		parameterLoc := b.loc(parameter)
		bodyFakeSource := delegateSource.WithKind(sema.DDelegatedPropertySetter)
		body := b.withBody(func() sema.ExprId {
			delegateAccess := b.delegateFieldAccess(bodyFakeSource, property)
			thisRef := b.delegateThisRef(bodyFakeSource, property, owner, isExtension, false)
			propertyRef := b.delegatePropertyRef(bodyFakeSource, property)
			value := b.generateResolvedAccessExpression(bodyFakeSource, parameterLoc)
			call := b.call(bodyFakeSource, hir.NamedRef(nSetValue, bodyFakeSource), delegateAccess,
				[]hir.Argument{positional(bodyFakeSource, thisRef), positional(bodyFakeSource, propertyRef), positional(bodyFakeSource, value)}, hir.OriginOperator)
			ret := b.expr(bodyFakeSource, alloc(&b.slabs.Return, hir.Return{Target: hir.ReturnTarget{Kind: hir.ReturnFunction, Function: b.declRef(accessorLoc)}, Result: call}))
			return b.singleExpressionBlock(firExpr(ret))
		})
		returnType := b.implicitUnitType()
		modifiers := (status & (visibilityBits | hir.ModInline | hir.ModStatic)) | hir.ModFinal
		b.setDecl(id, hir.Decl{Source: setterSource, Name: sema.NewName("<set>"), Modifiers: modifiers, Annotations: annotations,
			Kind: alloc(&b.slabs.AccessorDecl, hir.AccessorDecl{ValueParameters: []sema.DeclId{parameter}, ReturnType: returnType, Body: &body})})
		f.Setter = id
	}
}

// delegateFieldAccess is delegateAccess of generateAccessorsByDelegate.
func (b *builder) delegateFieldAccess(source hir.Source, property declLoc) sema.ExprId {
	return b.expr(source, alloc(&b.slabs.QualifiedAccess, hir.QualifiedAccess{Callee: hir.Reference{Kind: hir.RefDelegateField, Target: b.declRef(property), Source: source}}))
}

// toFirPropertyAccessor is KtPropertyAccessor?.toFirPropertyAccessor (0: no accessor).
func (b *builder) toFirPropertyAccessor(accessor ast.KtPropertyAccessor, hasAccessor bool, property ast.KtProperty, propertyTypeRef sema.TypeRefId, isGetter bool,
	accessorAnnotationsFromProperty, parameterAnnotationsFromProperty []sema.ExprId, isCompanionBlockMember bool) sema.DeclId {
	t := b.t
	propertyMods := b.mods(property.ModifierList(t))
	var accessorMods hir.Modifiers
	if hasAccessor {
		accessorMods = b.mods(accessor.ModifierList(t))
	}
	var modifiers hir.Modifiers
	visibility := propertyMods & visibilityBits
	if accessorMods&visibilityBits != 0 {
		visibility = accessorMods & visibilityBits
	}
	modifiers |= visibility | (accessorMods & modalityBits)
	for _, bit := range []hir.Modifiers{hir.ModInline, hir.ModExternal, hir.ModExpect} {
		if propertyMods.Has(bit) || accessorMods.Has(bit) {
			modifiers.Set(bit)
		}
	}
	if propertyMods.Has(hir.ModCompanion) || isCompanionBlockMember {
		modifiers.Set(hir.ModStatic)
	}
	propertyTypeRefToUse := b.copyTypeRef(b.typeLoc(propertyTypeRef), sema.DImplicitTypeRef, true)
	if hasAccessor && accessor.HasBody(t) {
		source := b.src(accessor.Node())
		declId := b.reserveDecl()
		var returnType sema.TypeRefId
		if isGetter {
			if r, ok := accessor.TypeReference(t); ok {
				returnType = b.toFirType(r)
			} else {
				returnType = propertyTypeRefToUse
			}
		} else {
			returnType = b.toFirOrUnitType(accessor.TypeReference(t))
		}
		annotations := append(append([]sema.ExprId(nil), accessorAnnotationsFromProperty...), b.extractAnnotations(accessor.AnnotationEntries(t))...)
		b.ctx.firFunctionTargets = append(b.ctx.firFunctionTargets, functionTarget{decl: b.loc(declId)})
		var valueParameters []sema.DeclId
		for _, p := range collect(accessor.ValueParameters(t)) {
			valueParameters = append(valueParameters, b.toFirValueParameter(p, propertyTypeRefToUse, vpSetter, append([]sema.ExprId(nil), parameterAnnotationsFromProperty...)))
		}
		if !isGetter && len(valueParameters) == 0 {
			paramType := b.copyTypeRef(b.typeLoc(propertyTypeRefToUse), 0, false)
			valueParameters = append(valueParameters, b.decl(hir.Decl{Source: source.WithKind(sema.DDefaultAccessorSetterValueParameter), Name: nDefaultValueParameter,
				Annotations: parameterAnnotationsFromProperty, Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: paramType})}))
		}
		cl, ok := accessor.ContractDescription(t)
		outerContract := b.obtainContractDescription(cl, ok)
		var body *hir.Code
		var innerContract *hir.ContractDescription
		b.withForcedLocalContext(func() { body, innerContract = b.buildFirBody(accessor.Node()) })
		b.ctx.firFunctionTargets = b.ctx.firFunctionTargets[:len(b.ctx.firFunctionTargets)-1]
		contract := outerContract
		if contract == nil {
			contract = innerContract
		}
		name := "<set>"
		if isGetter {
			name = "<get>"
		}
		b.setDecl(declId, hir.Decl{Source: source, Name: sema.NewName(name), Modifiers: modifiers, Annotations: annotations, Kind: alloc(&b.slabs.AccessorDecl, hir.AccessorDecl{
			IsGetter: isGetter, ValueParameters: valueParameters, ReturnType: returnType, Body: body, HasExpressionBody: !accessor.HasBlockBody(t), Contract: contract,
		})})
		return declId
	}
	if !hasAccessor && !isGetter && !property.IsVar(t) {
		return 0
	}
	var propertySource hir.Source
	if hasAccessor {
		propertySource = b.src(accessor.Node())
	} else if isGetter {
		propertySource = b.fake(property.Node(), sema.DDefaultAccessorGetter)
	} else {
		propertySource = b.fake(property.Node(), sema.DDefaultAccessorSetter)
	}
	var valueParameter ast.KtParameter
	hasValueParameter := false
	if hasAccessor {
		valueParameter, hasValueParameter = first(accessor.ValueParameters(t))
	}
	var annotations []sema.ExprId
	if hasAccessor {
		annotations = b.extractAnnotations(accessor.AnnotationEntries(t))
	}
	annotations = append(annotations, accessorAnnotationsFromProperty...)
	if isGetter {
		return b.defaultGetter(propertySource, propertyTypeRefToUse, modifiers, annotations)
	}
	var parameterSource sema.Src = sema.SrcNone
	var parameterSourceFull *hir.Source
	if hasValueParameter {
		s := b.src(valueParameter.Node())
		parameterSourceFull = &s
		parameterSource = s.Src
	}
	_ = parameterSource
	setter := b.defaultSetterWithSource(propertySource, propertyTypeRefToUse, parameterSourceFull, modifiers, annotations, parameterAnnotationsFromProperty)
	if hasValueParameter {
		if typeReference, ok := valueParameter.TypeReference(t); ok {
			typeRef := b.toFirType(typeReference)
			if a, ok := b.d(setter).Kind.(*hir.AccessorDecl); ok && len(a.ValueParameters) > 0 {
				if vp, ok := b.d(a.ValueParameters[0]).Kind.(*hir.ValueParameterDecl); ok {
					vp.TypeRef = typeRef
				}
			}
		}
	}
	return setter
}

// defaultGetter is FirDefaultPropertyGetter.
func (b *builder) defaultGetter(source hir.Source, returnType sema.TypeRefId, modifiers hir.Modifiers, annotations []sema.ExprId) sema.DeclId {
	return b.decl(hir.Decl{Source: source, Name: sema.NewName("<get>"), Modifiers: modifiers, Annotations: annotations,
		Kind: alloc(&b.slabs.AccessorDecl, hir.AccessorDecl{IsGetter: true, ReturnType: returnType, IsDefault: true})})
}

// defaultSetter is FirDefaultPropertySetter (parameterSource 0: the setter's source).
func (b *builder) defaultSetter(source hir.Source, propertyType sema.TypeRefId, parameterSource sema.Src, modifiers hir.Modifiers, annotations, parameterAnnotations []sema.ExprId) sema.DeclId {
	return b.defaultSetterWithSource(source, propertyType, nil, modifiers, annotations, parameterAnnotations)
}

func (b *builder) defaultSetterWithSource(source hir.Source, propertyType sema.TypeRefId, parameterSource *hir.Source, modifiers hir.Modifiers, annotations, parameterAnnotations []sema.ExprId) sema.DeclId {
	ps := source
	if parameterSource != nil {
		ps = *parameterSource
	}
	parameter := b.decl(hir.Decl{Source: ps.WithKind(sema.DDefaultAccessorSetterValueParameter), Name: nDefaultValueParameter,
		Annotations: parameterAnnotations, Kind: alloc(&b.slabs.ValueParameterDecl, hir.ValueParameterDecl{TypeRef: propertyType})})
	// FirImplicitUnitTypeRef(source)
	returnType := b.typeRef(source, alloc(&b.slabs.ImplicitBuiltinTypeRef, hir.ImplicitBuiltinTypeRef{Class: b.builtins.unit}))
	return b.decl(hir.Decl{Source: source, Name: sema.NewName("<set>"), Modifiers: modifiers, Annotations: annotations,
		Kind: alloc(&b.slabs.AccessorDecl, hir.AccessorDecl{ValueParameters: []sema.DeclId{parameter}, ReturnType: returnType, IsDefault: true})})
}

// toFirBackingField is KtBackingField?.toFirBackingField.
func (b *builder) toFirBackingField(field ast.KtBackingField, hasField bool, property ast.KtProperty, propertyReturnType sema.TypeRefId, annotationsFromProperty []sema.ExprId, isStatic bool) sema.DeclId {
	t := b.t
	propertyMods := b.mods(property.ModifierList(t))
	var fieldMods hir.Modifiers
	if hasField {
		fieldMods = b.mods(field.ModifierList(t))
	}
	modifiers := hir.ModPrivate | (fieldMods & modalityBits) | (fieldMods & hir.ModLateinit)
	for _, bit := range []hir.Modifiers{hir.ModInline, hir.ModExternal} {
		if propertyMods.Has(bit) || fieldMods.Has(bit) {
			modifiers.Set(bit)
		}
	}
	if isStatic {
		modifiers.Set(hir.ModStatic)
	}
	isVar := property.IsVar(t)
	if hasField {
		i, ok := field.Initializer(t)
		initializer := b.toInitializerExpression(i, ok, field.Node())
		typeRef := b.toFirOrImplicitType(field.TypeReference(t))
		annotations := append(b.extractAnnotations(field.AnnotationEntries(t)), annotationsFromProperty...)
		return b.decl(hir.Decl{Source: b.src(field.Node()), Name: nBackingField, Modifiers: modifiers, Annotations: annotations,
			Kind: alloc(&b.slabs.BackingFieldDecl, hir.BackingFieldDecl{TypeRef: typeRef, Initializer: initializer, IsVar: isVar})})
	}
	source := b.fake(property.Node(), sema.DDefaultAccessorBackingField)
	typeRef := b.copyTypeRef(b.typeLoc(propertyReturnType), sema.DDefaultAccessorBackingField, true)
	return b.decl(hir.Decl{Source: source, Name: nBackingField, Modifiers: modifiers, Annotations: annotationsFromProperty,
		Kind: alloc(&b.slabs.BackingFieldDecl, hir.BackingFieldDecl{TypeRef: typeRef, IsVar: isVar, IsDefault: true})})
}

// bType is the lambda parameter type (valueParameter.typeReference.toFirOrImplicitType()).
func bType(b *builder, parameter ast.KtParameter) sema.TypeRefId {
	return b.toFirOrImplicitType(parameter.TypeReference(b.t))
}

// constructorDefaultVisibility is constructorDefaultVisibility (as declared-modifier bits).
func constructorDefaultVisibility(t *syntax.Tree, owner ast.KtClassOrObject) hir.Modifiers {
	kind := t.Kind(owner.Node())
	switch {
	case kind == syntax.OBJECT_DECLARATION || owner.HasModifier(t, syntax.ENUM_KEYWORD) || kind == syntax.ENUM_ENTRY:
		return hir.ModPrivate
	case owner.HasModifier(t, syntax.SEALED_KEYWORD):
		return hir.ModProtected
	}
	return 0
}

// shouldGenerateDelegatedSuperCall is shouldGenerateDelegatedSuperCall.
func shouldGenerateDelegatedSuperCall(isAnySuperCall, isExpectClass, isEnumEntry, hasExplicitDelegatedCalls bool) bool {
	if isAnySuperCall {
		return false
	}
	if isExpectClass {
		return !isEnumEntry && hasExplicitDelegatedCalls
	}
	return true
}

// appliesToPrimaryConstructorParameter is AnnotationUseSiteTarget?.appliesToPrimaryConstructorParameter()
// for non-null targets.
func appliesToPrimaryConstructorParameter(target hir.AnnotationUseSiteTarget) bool {
	switch target {
	case hir.TargetConstructorParameter, hir.TargetReceiver, hir.TargetFile, hir.TargetAll:
		return true
	}
	return false
}

func children(t *syntax.Tree, n syntax.NodeID) []syntax.NodeID {
	var out []syntax.NodeID
	for c := n + 1; c < t.SubtreeEnd(n); c = t.SubtreeEnd(c) {
		out = append(out, c)
	}
	return out
}

// isCallTheFirstStatement is isCallTheFirstStatementForPsi.
func isCallTheFirstStatement(t *syntax.Tree, root syntax.NodeID) bool {
	stack := children(t, root)
	for i, j := 0, len(stack)-1; i < j; i, j = i+1, j-1 {
		stack[i], stack[j] = stack[j], stack[i]
	}
	for len(stack) > 0 {
		child := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		switch t.Kind(child) {
		case syntax.LBRACE, syntax.WHITE_SPACE, syntax.DOT, syntax.EOL_COMMENT, syntax.REFERENCE_EXPRESSION, syntax.ANNOTATION_ENTRY:
		case syntax.CALL_EXPRESSION:
			return true
		case syntax.DOT_QUALIFIED_EXPRESSION, syntax.ANNOTATED_EXPRESSION:
			c := children(t, child)
			for i := len(c) - 1; i >= 0; i-- {
				stack = append(stack, c[i])
			}
		default:
			return false
		}
	}
	return false
}

// functionCallHasLabel is firstFunctionCallInBlockHasLambdaArgumentWithLabelForPsi.
func functionCallHasLabel(t *syntax.Tree, root syntax.NodeID) bool {
	for _, c := range children(t, root) {
		if t.Kind(c) != syntax.CALL_EXPRESSION {
			continue
		}
		for _, l := range children(t, c) {
			if t.Kind(l) == syntax.LAMBDA_ARGUMENT {
				ch := children(t, l)
				return len(ch) == 1 && t.Kind(ch[0]) == syntax.LABELED_EXPRESSION
			}
		}
		return false
	}
	return false
}

func receiverOfAccess(arena *hir.Body, e sema.ExprId) (sema.ExprId, bool) {
	switch k := arena.Expr(e).Kind.(type) {
	case *hir.QualifiedAccess:
		return k.ExplicitReceiver, true
	case *hir.Call:
		return k.ExplicitReceiver, true
	}
	return 0, false
}

// isContractBlockFirCheck is FirStatement.isContractBlockFirCheck().
func isContractBlockFirCheck(arena *hir.Body, statement sema.ExprId) bool {
	c, ok := arena.Expr(statement).Kind.(*hir.Call)
	if !ok {
		return false
	}
	if n, ok := namedCallee(&c.Callee); !ok || n.String() != "contract" {
		return false
	}
	if len(c.Arguments) != 1 {
		return false
	}
	if _, ok := arena.Expr(c.Arguments[0].Expr).Kind.(*hir.AnonymousFunctionExpr); !ok {
		return false
	}
	receiver := c.ExplicitReceiver
	if receiver == 0 {
		return true
	}
	if _, isAccess := receiverOfAccess(arena, receiver); !isAccess {
		return true
	}
	checkReceiver := func(e sema.ExprId, expected string) bool {
		r, ok := receiverOfAccess(arena, e)
		if !ok || r == 0 {
			return false
		}
		qa, ok := arena.Expr(r).Kind.(*hir.QualifiedAccess)
		if !ok {
			return false
		}
		n, ok := namedCallee(&qa.Callee)
		return ok && n.String() == expected
	}
	if !checkReceiver(statement, "contracts") || !checkReceiver(receiver, "kotlin") {
		return false
	}
	ror, _ := receiverOfAccess(arena, receiver)
	if ror == 0 {
		return false
	}
	r, ok := receiverOfAccess(arena, ror)
	return ok && r == 0
}

// isTrailingLambdaOnNewLine is KtLambdaExpression.isTrailingLambdaOnNewLine.
func isTrailingLambdaOnNewLine(t *syntax.Tree, lambda syntax.NodeID) bool {
	parent, ok := t.ParentOK(lambda)
	if !ok {
		return false
	}
	if t.Kind(parent) == syntax.LABELED_EXPRESSION {
		if parent, ok = t.ParentOK(parent); !ok {
			return false
		}
	}
	if t.Kind(parent) != syntax.LAMBDA_ARGUMENT {
		return false
	}
	call, ok := t.ParentOK(parent)
	if !ok {
		return false
	}
	siblings := children(t, call)
	index := -1
	for i, s := range siblings {
		if s == parent {
			index = i
		}
	}
	for i := index - 1; i >= 0 && t.Kind(siblings[i]).IsTrivia(); i-- {
		if t.Kind(siblings[i]) == syntax.WHITE_SPACE && strings.Contains(t.Str(siblings[i]), "\n") {
			return true
		}
	}
	return false
}
