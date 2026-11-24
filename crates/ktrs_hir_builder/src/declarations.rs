//! Declarations.
//!
//! Port of the declaration visitors of PsiRawFirBuilder.kt (`visitKtFile`, `visitClassOrObject`,
//! `extractSuperTypeListEntriesTo`, `toFirConstructor`, `toFirEnumEntry`, `visitNamedFunction`,
//! `visitLambdaExpression`, `toFirProperty`, `toFirPropertyAccessor`, `toFirBackingField`,
//! `toFirValueParameter`, ...), of `DataClassMembersGenerator`, `generateAccessorsByDelegate`
//! (ConversionUtils.kt) and of the enum member generators (fir/tree/EnumClassUtils.kt) from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::hir::*;
use ktrs_sema::hir::AnnotationUseSiteTarget;
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_syntax::ast::*;
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::NodeId;
use smallvec::smallvec;

use crate::expressions::{local_property, positional, ValueParameterDeclaration};
use crate::types::safe_name;
use crate::{names, ArenaKey, Builder, DeclLoc, Fir, FunctionTarget, TypeRefLoc};

/// Declared modifier keywords as `Modifiers` bits.
pub(crate) fn modifiers_of(t: &ktrs_syntax::SyntaxTree, list: Option<KtModifierList>) -> Modifiers {
    let mut m = Modifiers::default();
    let Some(list) = list else { return m };
    for k in list.modifier_keywords(t) {
        let bit = match t.kind(k) {
            PUBLIC_KEYWORD => Modifiers::PUBLIC,
            PROTECTED_KEYWORD => Modifiers::PROTECTED,
            PRIVATE_KEYWORD => Modifiers::PRIVATE,
            INTERNAL_KEYWORD => Modifiers::INTERNAL,
            EXPECT_KEYWORD => Modifiers::EXPECT,
            ACTUAL_KEYWORD => Modifiers::ACTUAL,
            FINAL_KEYWORD => Modifiers::FINAL,
            OPEN_KEYWORD => Modifiers::OPEN,
            ABSTRACT_KEYWORD => Modifiers::ABSTRACT,
            SEALED_KEYWORD => Modifiers::SEALED,
            CONST_KEYWORD => Modifiers::CONST,
            EXTERNAL_KEYWORD => Modifiers::EXTERNAL,
            OVERRIDE_KEYWORD => Modifiers::OVERRIDE,
            LATEINIT_KEYWORD => Modifiers::LATEINIT,
            TAILREC_KEYWORD => Modifiers::TAILREC,
            VARARG_KEYWORD => Modifiers::VARARG,
            SUSPEND_KEYWORD => Modifiers::SUSPEND,
            INNER_KEYWORD => Modifiers::INNER,
            ENUM_KEYWORD => Modifiers::ENUM,
            ANNOTATION_KEYWORD => Modifiers::ANNOTATION,
            FUN_KEYWORD => Modifiers::FUN,
            COMPANION_KEYWORD => Modifiers::COMPANION,
            INLINE_KEYWORD => Modifiers::INLINE,
            VALUE_KEYWORD => Modifiers::VALUE,
            INFIX_KEYWORD => Modifiers::INFIX,
            OPERATOR_KEYWORD => Modifiers::OPERATOR,
            DATA_KEYWORD => Modifiers::DATA,
            OUT_KEYWORD => Modifiers::OUT,
            IN_KEYWORD => Modifiers::IN,
            REIFIED_KEYWORD => Modifiers::REIFIED,
            NOINLINE_KEYWORD => Modifiers::NOINLINE,
            CROSSINLINE_KEYWORD => Modifiers::CROSSINLINE,
            ERROR_KEYWORD => Modifiers::ERROR,
            _ => 0,
        };
        m.0 |= bit;
    }
    m
}

const VISIBILITY_BITS: u64 = Modifiers::PUBLIC | Modifiers::PROTECTED | Modifiers::PRIVATE | Modifiers::INTERNAL;
const MODALITY_BITS: u64 = Modifiers::FINAL | Modifiers::OPEN | Modifiers::ABSTRACT | Modifiers::SEALED;

/// Super type information computed by `extractSuperTypeListEntriesTo`.
struct SuperTypes {
    super_types: Vec<TypeRefId>,
    delegated_super_type: TypeRefLoc,
    declarations: Vec<DeclId>,
    delegate_fields: Vec<(u32, DeclId)>,
    primary_constructor: Option<DeclId>,
}

impl Builder<'_> {
    pub(crate) fn mods<N: KtModifierListOwner>(&self, owner: N) -> Modifiers {
        modifiers_of(self.t, owner.modifier_list(self.t))
    }

    /// The declaration at `loc` (any arena).
    pub(crate) fn arena_decl(&self, loc: DeclLoc) -> &Decl {
        if loc.key == self.key {
            self.d(loc.id)
        } else {
            &self.arena_ref(loc.key).decls[loc.id.idx()]
        }
    }

    // ======================================================================= file

    /// `visitKtFile`.
    pub(crate) fn visit_kt_file(&mut self, file_id: FileId) -> HirFile {
        let t = self.t;
        let Some(file) = KtFile::root(t) else {
            return self.finish(file_id, FqName::ROOT, Source::NONE, Vec::new(), Vec::new(), Vec::new());
        };
        let package_directive = file.package_directive(t);
        let package = match package_directive {
            // `KtPackageDirective.fqName` = `FqName(qualifiedName)`: the names joined with dots and
            // split again, so a quoted name with a dot is two segments (`a.`b.c`` is `a.b.c`).
            Some(p) => FqName::parse(&p.package_names(t).iter().map(|n| n.referenced_name(t)).collect::<Vec<_>>().join(".")),
            None => FqName::ROOT,
        };
        self.ctx.package_fq_name = package;
        let package_source = package_directive.map(|p| self.src(p.0)).unwrap_or(Source::NONE);
        let file_annotations = self.with_container(false, |b| {
            let entries = file.file_annotation_list(t).map(|l| l.annotation_entries(t)).unwrap_or_default();
            b.convert_annotation_entries(&entries)
        });
        let mut imports = Vec::new();
        for directive in file.import_directives(t).collect::<Vec<_>>() {
            imports.push(Import {
                source: self.src(directive.0),
                fq_name: directive.imported_fq_name_segments(t).map(|s| FqName::from_segments(s.into_iter().map(Name::identifier))),
                is_all_under: directive.is_all_under(t),
                alias: directive.alias_name(t).map(Name::identifier),
                alias_source: directive.alias(t).map(|a| self.src(a.0)).unwrap_or(Source::NONE),
            });
        }
        let mut declarations = Vec::new();
        for declaration in file.declarations(t).collect::<Vec<_>>() {
            match t.kind(declaration.0) {
                // Scripts are not supported (`.kts`).
                SCRIPT => {}
                DESTRUCTURING_DECLARATION => {
                    self.add_non_local_destructuring_declaration(&mut declarations, KtDestructuringDeclaration(declaration.0));
                }
                _ => {
                    if let Some(Fir::Decl(d)) = self.convert_element(declaration.0) {
                        declarations.push(d);
                    }
                }
            }
        }
        for dangling in file.dangling_modifier_lists(t).collect::<Vec<_>>() {
            declarations.push(self.build_error_non_local_declaration_for_dangling_modifier_list(dangling));
        }
        self.finish(file_id, package, package_source, imports, file_annotations, declarations)
    }

    fn finish(
        &mut self,
        id: FileId,
        package: FqName,
        package_source: Source,
        imports: Vec<Import>,
        file_annotations: Vec<ExprId>,
        declarations: Vec<DeclId>,
    ) -> HirFile {
        let mut arena = std::mem::take(&mut self.arena);
        // Raw HIR lives for the whole process: drop the growth slack of the arenas.
        arena.shrink_to_fit();
        let mut bodies = std::mem::take(&mut self.bodies);
        bodies.iter_mut().for_each(Body::shrink_to_fit);
        HirFile {
            id,
            package,
            package_source,
            imports,
            file_annotations,
            declarations,
            decls: arena.decls,
            type_refs: arena.type_refs,
            exprs: arena.exprs,
            expr_annotations: arena.expr_annotations,
            bodies: RawBodies::new(bodies),
        }
    }

    // ======================================================================= destructuring (non-local)

    /// `addNonLocalDestructuringDeclaration`.
    fn add_non_local_destructuring_declaration(&mut self, destination: &mut Vec<DeclId>, destructuring: KtDestructuringDeclaration) {
        let t = self.t;
        let is_companion_block_member = self.is_directly_inside_companion_block();
        let source = self.src(destructuring.0);
        // `buildNonLocalDestructuringDeclarationContainer`
        let container = self.reserve_decl();
        let (initializer, annotations) = self.with_container(false, |b| {
            let initializer = b.to_initializer_expression(destructuring.initializer(t), destructuring.0);
            let annotations = b.extract_annotations(destructuring);
            (initializer, annotations)
        });
        let initializer = match initializer {
            Some(i) => i,
            None => self.with_body(|b| b.error_expr(source, Diagnostic::syntax("Initializer required for destructuring declaration"))),
        };
        let return_type = self.implicit_type();
        let mut modifiers = Modifiers(Modifiers::PRIVATE | Modifiers::FINAL);
        if is_companion_block_member {
            modifiers.set(Modifiers::STATIC);
        }
        let getter_type = self.copy_type_ref(self.type_loc(return_type), None);
        let getter = self.default_getter(source.with_kind(Desugaring::DefaultAccessorGetter), getter_type, modifiers, Vec::new());
        let mut property = local_property(return_type, Some(initializer), false);
        property.is_local = self.ctx.in_local_context;
        property.getter = Some(getter);
        property.is_destructuring_container = true;
        self.set_decl(
            container,
            Decl {
                source,
                name: *names::DESTRUCT_,
                origin: DeclOrigin::DestructuringDeclarationContainer,
                modifiers,
                annotations: annotations.into(),
                kind: DeclKind::Property(property),
            },
        );
        destination.push(container);
        let container_loc = self.loc(container);
        let mut statements = Vec::new();
        let entries = self.add_destructuring_variables(&mut statements, destructuring, container_loc, false, false, true, is_companion_block_member);
        for e in entries {
            if let DeclKind::Property(p) = &mut self.d_mut(e).kind {
                p.destructuring_container = Some(container);
            }
            destination.push(e);
        }
    }

    // ======================================================================= classes

    /// `visitClassOrObject`.
    pub(crate) fn visit_class_or_object(&mut self, class_or_object: KtClassOrObject) -> DeclId {
        let t = self.t;
        let is_local_within_parent = !KtDeclaration(class_or_object.0).is_class_body_member(t) && class_or_object.is_local(t);
        let class_is_expect = class_or_object.has_expect_modifier(t) || self.ctx.container_is_expect;
        let source = self.src(class_or_object.0);
        let name = safe_name(class_or_object.name(t));
        let is_companion_block_member = self.is_directly_inside_companion_block();
        let id = self.with_child_class_name(name, class_is_expect, is_local_within_parent, |b| {
            let class_id = b.current_class_id();
            b.with_container(false, |b| {
                let is_local = b.ctx.in_local_context;
                let class_kind = match t.kind(class_or_object.0) {
                    OBJECT_DECLARATION => ClassKind::Object,
                    _ => {
                        let c = KtClass(class_or_object.0);
                        if c.is_interface(t) {
                            ClassKind::Interface
                        } else if c.is_enum(t) {
                            ClassKind::EnumClass
                        } else if class_or_object.is_annotation(t) {
                            ClassKind::AnnotationClass
                        } else {
                            ClassKind::Class
                        }
                    }
                };
                let mut modifiers = b.mods(class_or_object);
                if is_local {
                    modifiers.set(Modifiers::LOCAL);
                }
                if class_is_expect {
                    modifiers.set(Modifiers::EXPECT);
                }
                if is_companion_block_member {
                    modifiers.set(Modifiers::IN_COMPANION_BLOCK);
                }
                let type_parameters = b.convert_type_parameters(class_or_object);
                let is_inner = modifiers.has(Modifiers::INNER);
                let decl_id = b.reserve_decl();
                b.with_captured_type_parameters(is_inner || is_local, &type_parameters.clone(), |b| {
                    let annotations = b.extract_annotations(class_or_object);
                    let outer_type_parameters = b.append_outer_type_parameters(true);
                    let delegated_self_type = b.to_delegated_self_type(class_or_object.0, class_id, &type_parameters, &outer_type_parameters);
                    b.ctx.dispatch_receiver_types_stack.push(class_id);
                    let super_types = b.extract_super_type_list_entries_to(
                        class_or_object,
                        source,
                        Some(b.type_loc(delegated_self_type)),
                        None,
                        class_kind,
                        class_is_expect,
                        modifiers,
                        class_id,
                    );
                    let mut declarations = super_types.declarations;
                    // Properties from the primary constructor's `val`/`var` parameters.
                    let mut zipped: Vec<(KtParameter, DeclId)> = Vec::new();
                    if let (Some(pc), Some(fir_pc)) = (class_or_object.primary_constructor(t), super_types.primary_constructor) {
                        let fir_params = match &b.d(fir_pc).kind {
                            DeclKind::Constructor(c) => c.value_parameters.clone(),
                            _ => Vec::new().into(),
                        };
                        for (kt_parameter, fir_parameter) in pc.value_parameters(t).into_iter().zip(fir_params) {
                            if kt_parameter.has_val_or_var(t) {
                                let p = b.parameter_to_fir_property(kt_parameter, fir_parameter);
                                declarations.push(p);
                                zipped.push((kt_parameter, p));
                            }
                        }
                    }
                    b.add_declarations(
                        &mut declarations,
                        class_or_object.body(t),
                        super_types.delegated_super_type,
                        delegated_self_type,
                        class_or_object,
                    );
                    if let Some(body) = class_or_object.body(t) {
                        for dangling in body.dangling_modifier_lists(t).collect::<Vec<_>>() {
                            declarations.push(b.build_error_non_local_declaration_for_dangling_modifier_list(dangling));
                        }
                    }
                    if class_or_object.has_modifier(t, DATA_KEYWORD) {
                        if let Some(fir_pc) = super_types.primary_constructor {
                            // `zippedParameters`: `val` parameters zipped with all properties so far.
                            let properties: Vec<DeclId> =
                                declarations.iter().copied().filter(|d| matches!(b.d(*d).kind, DeclKind::Property(_))).collect();
                            let val_params: Vec<KtParameter> =
                                class_or_object.primary_constructor_parameters(t).into_iter().filter(|p| p.has_val_or_var(t)).collect();
                            let zipped: Vec<(KtParameter, DeclId)> = val_params.into_iter().zip(properties).collect();
                            let source_node = class_or_object.primary_constructor(t).map(|p| p.0).unwrap_or(class_or_object.0);
                            b.generate_data_class_members(&mut declarations, source_node, class_kind, fir_pc, &zipped);
                        }
                    }
                    let _ = zipped;
                    if class_or_object.has_modifier(t, ENUM_KEYWORD) {
                        b.generate_enum_members(&mut declarations, source, class_id, class_is_expect, is_local);
                    }
                    let companion = declarations
                        .iter()
                        .copied()
                        .find(|d| matches!(b.d(*d).kind, DeclKind::Class(_)) && b.d(*d).modifiers.has(Modifiers::COMPANION));
                    let context_parameters = b.add_context_parameters(class_or_object.context_parameter_lists(t));
                    b.set_decl(
                        decl_id,
                        Decl {
                            source,
                            name,
                            origin: DeclOrigin::Source,
                            modifiers,
                            annotations: annotations.into(),
                            kind: DeclKind::Class(Box::new(ClassDecl {
                                class_id,
                                class_kind,
                                type_parameters: type_parameters.clone(),
                                outer_type_parameters,
                                context_parameters,
                                super_types: super_types.super_types,
                                declarations,
                                companion,
                                delegate_fields: super_types.delegate_fields,
                                is_local,
                            })),
                        },
                    );
                });
                decl_id
            })
        });
        id
    }

    /// `toDelegatedSelfType`: the class type with its type parameters as arguments.
    fn to_delegated_self_type(&mut self, node: NodeId, class_id: ClassId, own: &[DeclId], outer: &[DeclRef]) -> TypeRefId {
        let source = self.fake(node, Desugaring::ClassSelfTypeRef);
        let mut args = smallvec![];
        for p in own {
            args.push(self.type_ref(Source::NONE, TypeRefKind::TypeParameter(DeclRef::Local(*p))));
        }
        for p in outer {
            args.push(self.type_ref(Source::NONE, TypeRefKind::TypeParameter(*p)));
        }
        self.type_ref(source, TypeRefKind::Generated { class: class_id, args })
    }

    /// `addDeclarations`.
    fn add_declarations(
        &mut self,
        declarations: &mut Vec<DeclId>,
        class_body: Option<KtClassBody>,
        delegated_super_type: TypeRefLoc,
        delegated_self_type: TypeRefId,
        owner: KtClassOrObject,
    ) {
        let t = self.t;
        let Some(class_body) = class_body else { return };
        for element in class_body.declarations_and_companion_blocks(t).collect::<Vec<_>>() {
            match element {
                KtDeclarationOrCompanionBlock::Declaration(d) if t.kind(d.0) == DESTRUCTURING_DECLARATION => {
                    self.add_non_local_destructuring_declaration(declarations, KtDestructuringDeclaration(d.0));
                }
                KtDeclarationOrCompanionBlock::Declaration(d) => {
                    if let Some(decl) = self.to_fir_declaration(d, delegated_super_type, delegated_self_type, owner) {
                        declarations.push(decl);
                    }
                }
                KtDeclarationOrCompanionBlock::CompanionBlock(block) => {
                    let old = self.ctx.current_companion_block_owner;
                    self.ctx.current_companion_block_owner = Some(self.ctx.container_depth);
                    let body = block.body(t);
                    self.add_declarations(declarations, body, delegated_super_type, delegated_self_type, owner);
                    if let Some(body) = body {
                        for dangling in body.dangling_modifier_lists(t).collect::<Vec<_>>() {
                            declarations.push(self.build_error_non_local_declaration_for_dangling_modifier_list(dangling));
                        }
                    }
                    self.ctx.current_companion_block_owner = old;
                }
            }
        }
    }

    /// `KtDeclaration.toFirDeclaration`.
    fn to_fir_declaration(
        &mut self,
        declaration: KtDeclaration,
        delegated_super_type: TypeRefLoc,
        delegated_self_type: TypeRefId,
        owner: KtClassOrObject,
    ) -> Option<DeclId> {
        let t = self.t;
        match t.kind(declaration.0) {
            SECONDARY_CONSTRUCTOR => {
                let c = KtSecondaryConstructor(declaration.0);
                let delegated = if c.is_delegated_call_to_this(t) { self.type_loc(delegated_self_type) } else { delegated_super_type };
                let d = self.secondary_constructor_to_fir(c, delegated, delegated_self_type, owner);
                if self.is_directly_inside_companion_block() {
                    self.d_mut(d).modifiers.set(Modifiers::IN_COMPANION_BLOCK);
                }
                Some(d)
            }
            ENUM_ENTRY => {
                let owner_class_has_default_constructor = match owner.primary_constructor(t) {
                    Some(pc) => pc.value_parameters(t).is_empty(),
                    None => {
                        let constructors = owner.secondary_constructors(t);
                        constructors.is_empty() || constructors.iter().any(|c| c.value_parameters(t).is_empty())
                    }
                };
                Some(self.to_fir_enum_entry(KtEnumEntry(declaration.0), delegated_self_type, owner_class_has_default_constructor))
            }
            PROPERTY => Some(self.to_fir_property(KtProperty(declaration.0), true)),
            CLASS_INITIALIZER => {
                let d = self.build_anonymous_initializer(KtAnonymousInitializer(declaration.0));
                if self.is_directly_inside_companion_block() {
                    self.d_mut(d).modifiers.set(Modifiers::IN_COMPANION_BLOCK);
                }
                Some(d)
            }
            _ => match self.convert_element(declaration.0) {
                Some(Fir::Decl(d)) => Some(d),
                // Non-declarations cannot be class members (FIR fails with a cast exception).
                _ => None,
            },
        }
    }

    /// `extractSuperTypeListEntriesTo`.
    #[allow(clippy::too_many_arguments)]
    fn extract_super_type_list_entries_to(
        &mut self,
        class_or_object: KtClassOrObject,
        container_source: Source,
        delegated_self_type_ref: Option<TypeRefLoc>,
        delegated_enum_super_type_ref: Option<TypeRefLoc>,
        class_kind: ClassKind,
        containing_class_is_expect_class: bool,
        container_modifiers: Modifiers,
        constructed_class_id: ClassId,
    ) -> SuperTypes {
        let t = self.t;
        let mut super_types = Vec::new();
        let mut super_type_call_entry: Option<KtSuperTypeCallEntry> = None;
        let mut all_super_type_call_entries: Vec<(KtSuperTypeCallEntry, TypeRefLoc)> = Vec::new();
        let mut delegated_super_type_ref: Option<TypeRefLoc> = None;
        let mut delegate_fields: Vec<(u32, DeclId)> = Vec::new();
        for (index, entry) in class_or_object.super_type_list_entries(t).into_iter().enumerate() {
            match t.kind(entry.0) {
                SUPER_TYPE_ENTRY => {
                    let r = self.to_fir_or_error_type(entry.type_reference(t));
                    super_types.push(r);
                }
                SUPER_TYPE_CALL_ENTRY => {
                    let call_entry = KtSuperTypeCallEntry(entry.0);
                    let r = self.to_fir_or_error_type(call_entry.type_reference(t));
                    super_types.push(r);
                    delegated_super_type_ref = Some(self.type_loc(r));
                    super_type_call_entry = Some(call_entry);
                    all_super_type_call_entries.push((call_entry, self.type_loc(r)));
                }
                DELEGATED_SUPER_TYPE_ENTRY => {
                    let delegated = KtDelegatedSuperTypeEntry(entry.0);
                    let r = self.to_fir_or_error_type(delegated.type_reference(t));
                    super_types.push(r);
                    let field = self.build_field_for_supertype_delegate(delegated, r, delegate_fields.len());
                    delegate_fields.push((index as u32, field));
                }
                _ => {}
            }
        }

        let is_class = t.kind(class_or_object.0) == CLASS;
        if is_class && class_kind == ClassKind::EnumClass && super_type_call_entry.is_none() {
            // `Enum<E>` with the self type as argument.
            let args = match delegated_self_type_ref {
                Some(s) => smallvec![self.copy_type_ref(s, None)],
                None => smallvec![],
            };
            let r = self.type_ref(container_source.with_kind(Desugaring::EnumSuperTypeRef), TypeRefKind::Generated { class: self.builtins.enum_, args });
            super_types.push(r);
            delegated_super_type_ref = Some(self.type_loc(r));
        } else if is_class && class_kind == ClassKind::AnnotationClass {
            let a = self.implicit_builtin(self.builtins.annotation);
            super_types.push(a);
            if delegated_super_type_ref.is_none() {
                let any = self.implicit_any_type();
                delegated_super_type_ref = Some(self.type_loc(any));
            }
        }

        let is_kotlin_any = constructed_class_id == self.builtins.any;
        let default_super_type_class = if container_modifiers.has(Modifiers::ERROR) { self.builtins.rich_error } else { self.builtins.any };
        let default_delegated_super_type_ref = if class_kind == ClassKind::EnumEntry && is_class {
            match delegated_enum_super_type_ref {
                Some(r) => r,
                None => {
                    let any = self.implicit_any_type();
                    self.type_loc(any)
                }
            }
        } else if super_types.is_empty() && !is_kotlin_any {
            let r = self.implicit_builtin(default_super_type_class);
            self.type_loc(r)
        } else {
            let r = self.implicit_type();
            self.type_loc(r)
        };
        if super_types.is_empty() && !is_kotlin_any {
            let class_is_kotlin_nothing = constructed_class_id == self.builtins.nothing;
            let r = self.implicit_builtin(default_super_type_class);
            if !class_is_kotlin_nothing {
                super_types.push(r);
            }
            delegated_super_type_ref = Some(self.type_loc(r));
        }
        let delegated_super_type_ref = delegated_super_type_ref.unwrap_or(default_delegated_super_type_ref);

        let should_generate_implicit_primary_constructor = !class_or_object.has_secondary_constructors(t)
            && !containing_class_is_expect_class
            && !(is_class && class_or_object.is_interface(t));
        let primary = class_or_object.primary_constructor(t);
        let has_primary_constructor = primary.is_some() || should_generate_implicit_primary_constructor;
        let mut declarations = Vec::new();
        let mut primary_constructor = None;
        if has_primary_constructor || super_type_call_entry.is_some() {
            // `isImplicitlyActual`
            let is_implicitly_actual = container_modifiers.has(Modifiers::ACTUAL)
                && (container_modifiers.has(Modifiers::INLINE)
                    || container_modifiers.has(Modifiers::VALUE)
                    || class_kind == ClassKind::AnnotationClass);
            let self_type = match delegated_self_type_ref {
                Some(s) => s,
                None => delegated_super_type_ref,
            };
            let c = self.primary_constructor_to_fir(
                primary,
                super_type_call_entry,
                Some(delegated_super_type_ref),
                self_type,
                class_or_object,
                &all_super_type_call_entries,
                containing_class_is_expect_class,
                !has_primary_constructor,
                is_implicitly_actual,
                is_kotlin_any,
            );
            declarations.push(c);
            primary_constructor = Some(c);
        }
        declarations.extend(delegate_fields.iter().map(|(_, f)| *f));
        SuperTypes { super_types, delegated_super_type: delegated_super_type_ref, declarations, delegate_fields, primary_constructor }
    }

    /// `buildFieldForSupertypeDelegate`.
    fn build_field_for_supertype_delegate(&mut self, entry: KtDelegatedSuperTypeEntry, type_ref: TypeRefId, field_ord: usize) -> DeclId {
        let t = self.t;
        let delegate_source = self.fake(entry.0, Desugaring::ClassDelegationField);
        let return_type = self.copy_type_ref(self.type_loc(type_ref), Some(Desugaring::ClassDelegationField));
        let initializer = self.with_container(false, |b| {
            b.with_body(|b| b.to_fir_expression(entry.delegate_expression(t).map(|e| e.0), "Should have delegate", entry.0))
        });
        let mut modifiers = Modifiers(Modifiers::PRIVATE | Modifiers::FINAL);
        if self.ctx.in_local_context {
            modifiers.set(Modifiers::LOCAL);
        }
        self.decl(Decl {
            source: delegate_source,
            name: Name::new(&format!("$$delegate_{field_ord}")),
            origin: DeclOrigin::DelegateField,
            modifiers,
            annotations: Vec::new().into(),
            kind: DeclKind::Field { type_ref: return_type, initializer },
        })
    }

    /// `KtPrimaryConstructor?.toFirConstructor`.
    #[allow(clippy::too_many_arguments)]
    fn primary_constructor_to_fir(
        &mut self,
        constructor: Option<KtPrimaryConstructor>,
        super_type_call_entry: Option<KtSuperTypeCallEntry>,
        delegated_super_type_ref: Option<TypeRefLoc>,
        delegated_self_type_ref: TypeRefLoc,
        owner: KtClassOrObject,
        all_super_type_call_entries: &[(KtSuperTypeCallEntry, TypeRefLoc)],
        containing_class_is_expect_class: bool,
        is_error_constructor: bool,
        is_implicitly_actual: bool,
        is_kotlin_any: bool,
    ) -> DeclId {
        let t = self.t;
        self.with_container(false, |b| {
            let constructor_source = match constructor {
                Some(c) => b.src(c.0),
                None => b.fake(owner.0, Desugaring::ImplicitConstructor),
            };
            let generate_delegated_super_call = should_generate_delegated_super_call(
                is_kotlin_any,
                containing_class_is_expect_class,
                t.kind(owner.0) == ENUM_ENTRY,
                !all_super_type_call_entries.is_empty(),
            );
            let delegated_call = if generate_delegated_super_call {
                Some(b.with_body(|b| {
                    if all_super_type_call_entries.len() <= 1 {
                        let r = delegated_super_type_ref.unwrap_or(delegated_self_type_ref);
                        b.build_delegated_call(super_type_call_entry, r, constructor_source)
                    } else {
                        let calls =
                            all_super_type_call_entries.iter().map(|(e, r)| b.build_delegated_call(Some(*e), *r, constructor_source)).collect();
                        b.expr(Source::NONE, ExprKind::MultiDelegatedConstructorCall { calls })
                    }
                }))
            } else {
                None
            };
            let mut modifiers = match constructor {
                Some(c) => b.mods(c),
                None => Modifiers::default(),
            };
            modifiers.0 &= !MODALITY_BITS;
            modifiers.set(Modifiers::FINAL);
            if modifiers.0 & VISIBILITY_BITS == 0 {
                modifiers.0 |= constructor_default_visibility(t, owner);
            }
            if b.ctx.container_is_expect {
                modifiers.set(Modifiers::EXPECT);
            }
            if is_implicitly_actual {
                modifiers.set(Modifiers::ACTUAL);
            }
            if owner.has_inner_modifier(t) {
                modifiers.set(Modifiers::INNER);
            }
            let return_type = if delegated_self_type_ref.key == b.key {
                delegated_self_type_ref.id
            } else {
                b.copy_type_ref(delegated_self_type_ref, None)
            };
            let context_parameters = match constructor {
                Some(c) => b.add_context_parameters(c.context_parameter_lists(t)),
                None => Vec::new(),
            };
            let annotations = match constructor {
                Some(c) => b.extract_annotations(c),
                None => Vec::new(),
            };
            let decl_id = b.reserve_decl();
            let value_parameters = match constructor {
                Some(c) => {
                    let params = c.value_parameters(t);
                    params.into_iter().map(|p| b.to_fir_value_parameter(p, None, ValueParameterDeclaration::PrimaryConstructor, Vec::new())).collect()
                }
                None => Vec::new(),
            };
            b.set_decl(
                decl_id,
                Decl {
                    source: constructor_source,
                    name: *names::INIT_,
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations: annotations.into(),
                    kind: DeclKind::Constructor(ConstructorDecl {
                        is_primary: true,
                        is_error: is_error_constructor,
                        type_parameters: Vec::new().into(),
                        context_parameters: context_parameters.into(),
                        value_parameters: value_parameters.into(),
                        return_type,
                        delegated_call,
                        body: None,
                        contract: None,
                        is_local: b.ctx.in_local_context,
                    }),
                },
            );
            decl_id
        })
    }

    /// `buildDelegatedCall` of `toFirConstructor`.
    fn build_delegated_call(&mut self, entry: Option<KtSuperTypeCallEntry>, delegated_type_ref: TypeRefLoc, constructor_source: Source) -> ExprId {
        let t = self.t;
        let constructed_type = self.copy_type_ref(delegated_type_ref, Some(Desugaring::ImplicitTypeRef));
        let source = match entry {
            Some(e) => self.src(e.0),
            None => constructor_source.with_kind(Desugaring::DelegatingConstructorCall),
        };
        let callee_source = match entry.and_then(|e| e.callee_expression(t)) {
            Some(c) => self.fake(c.0, Desugaring::DelegatingConstructorCall),
            None => source.with_kind(Desugaring::DelegatingConstructorCall),
        };
        let arguments = match entry {
            Some(e) => self.extract_arguments(&e.value_arguments(t)),
            None => Vec::new(),
        };
        let callee = Reference::Super { label: None, super_type: constructed_type, source: callee_source };
        self.expr(source, ExprKind::DelegatedConstructorCall { is_this: false, constructed_type, callee, callee_source, arguments: arguments.into(), resolved: None })
    }

    /// `KtSecondaryConstructor.toFirConstructor`.
    fn secondary_constructor_to_fir(
        &mut self,
        constructor: KtSecondaryConstructor,
        delegated_type_ref: TypeRefLoc,
        self_type_ref: TypeRefId,
        owner: KtClassOrObject,
    ) -> DeclId {
        let t = self.t;
        let decl_id = self.reserve_decl();
        self.with_container(false, |b| {
            let source = b.src(constructor.0);
            let mut modifiers = b.mods(constructor);
            modifiers.0 &= !MODALITY_BITS;
            modifiers.set(Modifiers::FINAL);
            if modifiers.0 & VISIBILITY_BITS == 0 {
                modifiers.0 |= constructor_default_visibility(t, owner);
            }
            let is_expect = modifiers.has(Modifiers::EXPECT) || b.ctx.container_is_expect;
            if is_expect {
                modifiers.set(Modifiers::EXPECT);
            }
            if owner.has_inner_modifier(t) {
                modifiers.set(Modifiers::INNER);
            }
            let context_parameters = b.add_context_parameters(constructor.context_parameter_lists(t));
            let delegated_call = if !owner.has_modifier(t, EXTERNAL_KEYWORD) && !is_expect || constructor.is_explicit_delegation_call(t) {
                Some(b.with_body(|b| b.convert_constructor_delegation_call(constructor, delegated_type_ref)))
            } else {
                None
            };
            let target = FunctionTarget { label_name: None, is_lambda: false, is_anonymous: false, decl: b.loc(decl_id) };
            b.ctx.fir_function_targets.push(target);
            let annotations = b.extract_annotations(constructor);
            let params = constructor.value_parameters(t);
            let value_parameters =
                params.into_iter().map(|p| b.to_fir_value_parameter(p, None, ValueParameterDeclaration::Function, Vec::new())).collect();
            let (body, contract) = b.with_forced_local_context(|b| b.build_fir_body(constructor.0));
            b.ctx.fir_function_targets.pop();
            b.set_decl(
                decl_id,
                Decl {
                    source,
                    name: *names::INIT_,
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations: annotations.into(),
                    kind: DeclKind::Constructor(ConstructorDecl {
                        is_primary: false,
                        is_error: false,
                        type_parameters: Vec::new().into(),
                        context_parameters: context_parameters.into(),
                        value_parameters,
                        return_type: self_type_ref,
                        delegated_call,
                        body,
                        contract: contract.map(Box::new),
                        is_local: b.ctx.in_local_context,
                    }),
                },
            );
        });
        decl_id
    }

    /// `KtConstructorDelegationCall.convert`.
    fn convert_constructor_delegation_call(&mut self, constructor: KtSecondaryConstructor, delegated_type: TypeRefLoc) -> ExprId {
        let t = self.t;
        let Some(call) = constructor.delegation_call(t) else {
            // The parser always creates a (possibly empty) delegation call.
            let source = self.fake(constructor.0, Desugaring::ImplicitConstructor);
            let constructed_type = self.copy_type_ref(delegated_type, Some(Desugaring::ImplicitTypeRef));
            return self.expr(
                source,
                ExprKind::DelegatedConstructorCall {
                    is_this: true,
                    constructed_type,
                    callee: Reference::This { label: None, source },
                    callee_source: source,
                    arguments: Vec::new().into(),
                    resolved: None,
                },
            );
        };
        let is_this = call.is_call_to_this(t);
        let is_implicit = call.is_implicit(t);
        let source = if is_implicit { self.fake(call.0, Desugaring::ImplicitConstructor) } else { self.src(call.0) };
        let constructed_type = self.copy_type_ref(delegated_type, Some(Desugaring::ImplicitTypeRef));
        let callee_kind = if is_implicit { Desugaring::ImplicitConstructor } else { Desugaring::DelegatingConstructorCall };
        let callee_source = match call.callee_expression(t) {
            Some(c) => self.fake(c.0, callee_kind),
            None => source.with_kind(callee_kind),
        };
        let arguments = self.extract_arguments(&call.value_arguments(t));
        let callee = if is_this {
            Reference::This { label: None, source: callee_source }
        } else {
            Reference::Super { label: None, super_type: constructed_type, source: callee_source }
        };
        self.expr(source, ExprKind::DelegatedConstructorCall { is_this, constructed_type, callee, callee_source, arguments: arguments.into(), resolved: None })
    }

    /// `KtEnumEntry.toFirEnumEntry`.
    fn to_fir_enum_entry(&mut self, entry: KtEnumEntry, delegated_enum_self_type_ref: TypeRefId, owner_class_has_default_constructor: bool) -> DeclId {
        let t = self.t;
        let containing_class_is_expect_class = entry.has_expect_modifier(t) || self.ctx.container_is_expect;
        let name = safe_name(entry.name(t));
        let source = self.src(entry.0);
        let mut modifiers = Modifiers(Modifiers::PUBLIC | Modifiers::FINAL | Modifiers::STATIC);
        if containing_class_is_expect_class {
            modifiers.set(Modifiers::EXPECT);
        }
        let enum_self = self.type_loc(delegated_enum_self_type_ref);
        self.with_container(false, |b| {
            let trivial = owner_class_has_default_constructor
                && entry.initializer_list(t).is_none()
                && entry.annotation_entries(t).is_empty()
                && entry.body(t).is_none();
            let (annotations, initializer) = if trivial {
                (Vec::new(), None)
            } else {
                let annotations = b.extract_annotations(entry);
                let initializer = b.with_body(|b| {
                    b.with_child_class_name(name, false, false, |b| {
                        b.enum_entry_anonymous_object(entry, enum_self, containing_class_is_expect_class)
                    })
                });
                (annotations, Some(initializer))
            };
            b.decl(Decl {
                source,
                name,
                origin: DeclOrigin::Source,
                modifiers,
                annotations: annotations.into(),
                kind: DeclKind::EnumEntry { return_type: delegated_enum_self_type_ref, initializer },
            })
        })
    }

    /// The anonymous object initializer of an enum entry.
    fn enum_entry_anonymous_object(&mut self, entry: KtEnumEntry, enum_self: TypeRefLoc, containing_class_is_expect_class: bool) -> ExprId {
        let t = self.t;
        let enum_entry_source = self.fake(entry.0, Desugaring::EnumInitializer);
        let anonymous_id = ClassId::new(self.ctx.package_fq_name, FqName::ROOT.child(*names::ANONYMOUS_), true);
        let decl_id = self.reserve_decl();
        let delegated_entry_self_type =
            self.type_ref(self.fake(entry.0, Desugaring::ClassSelfTypeRef), TypeRefKind::Generated { class: anonymous_id, args: smallvec![] });
        let dispatch_len = self.ctx.dispatch_receiver_types_stack.len();
        self.ctx.dispatch_receiver_types_stack.push(anonymous_id);
        let super_type = self.copy_type_ref(enum_self, None);
        let super_type_call_entry =
            entry.initializer_list(t).and_then(|l| l.initializers(t).find(|e| t.kind(e.0) == SUPER_TYPE_CALL_ENTRY)).map(|e| KtSuperTypeCallEntry(e.0));
        // `correctedEnumSelfTypeRef`: the enum type with the source of the entry's callee type.
        let corrected = self.copy_type_ref(enum_self, None);
        let corrected_source = match super_type_call_entry.and_then(|e| e.callee_expression(t)).and_then(|c| c.type_reference(t)) {
            Some(r) => self.src(r.0),
            None => self.tr(delegated_entry_self_type).source,
        };
        self.arena.type_refs[corrected.idx()].source = corrected_source;
        let mut declarations = Vec::new();
        let corrected_loc = self.type_loc(corrected);
        let constructor = self.primary_constructor_to_fir(
            None,
            super_type_call_entry,
            Some(corrected_loc),
            self.type_loc(delegated_entry_self_type),
            KtClassOrObject(entry.0),
            &[],
            containing_class_is_expect_class,
            false,
            false,
            false,
        );
        declarations.push(constructor);
        self.with_child_class_name(*names::ANONYMOUS_, false, true, |b| {
            b.add_declarations(&mut declarations, entry.body(t), corrected_loc, delegated_entry_self_type, KtClassOrObject(entry.0));
            if let Some(body) = entry.body(t) {
                for dangling in body.dangling_modifier_lists(t).collect::<Vec<_>>() {
                    declarations.push(b.build_error_non_local_declaration_for_dangling_modifier_list(dangling));
                }
            }
        });
        self.ctx.dispatch_receiver_types_stack.truncate(dispatch_len);
        self.set_decl(
            decl_id,
            Decl {
                source: enum_entry_source,
                name: *names::ANONYMOUS_,
                origin: DeclOrigin::Source,
                modifiers: Modifiers(Modifiers::LOCAL | Modifiers::FINAL),
                annotations: Vec::new().into(),
                kind: DeclKind::AnonymousObject(Box::new(ClassDecl {
                    class_id: anonymous_id,
                    class_kind: ClassKind::EnumEntry,
                    type_parameters: Vec::new(),
                    outer_type_parameters: Vec::new(),
                    context_parameters: Vec::new(),
                    super_types: vec![super_type],
                    declarations,
                    companion: None,
                    delegate_fields: Vec::new(),
                    is_local: true,
                })),
            },
        );
        self.expr(enum_entry_source, ExprKind::AnonymousObject(decl_id))
    }

    /// `visitObjectLiteralExpression`.
    pub(crate) fn visit_object_literal_expression(&mut self, expression: KtObjectLiteralExpression) -> ExprId {
        let t = self.t;
        let source = self.src(expression.0);
        let Some(object_declaration) = expression.object_declaration(t) else {
            return self.error_expr(source, Diagnostic::syntax("Object literal without declaration"));
        };
        let object = KtClassOrObject(object_declaration.0);
        self.with_child_class_name(*names::ANONYMOUS_, false, true, |b| {
            let object_source = b.src(object_declaration.0);
            let anonymous_id = ClassId::new(b.ctx.package_fq_name, FqName::ROOT.child(*names::ANONYMOUS_), true);
            let type_parameters = b.convert_type_parameters(object);
            let decl_id = b.reserve_decl();
            b.with_captured_type_parameters(true, &type_parameters.clone(), |b| {
                let outer_type_parameters = b.append_outer_type_parameters(true);
                let delegated_self_type = b.to_delegated_self_type(object_declaration.0, anonymous_id, &type_parameters, &outer_type_parameters);
                b.ctx.dispatch_receiver_types_stack.push(anonymous_id);
                let annotations = b.extract_annotations(object);
                let super_types = b.extract_super_type_list_entries_to(
                    object,
                    object_source,
                    Some(b.type_loc(delegated_self_type)),
                    None,
                    ClassKind::Class,
                    false,
                    Modifiers::default(),
                    anonymous_id,
                );
                let mut declarations = super_types.declarations;
                b.add_declarations(&mut declarations, object.body(t), super_types.delegated_super_type, delegated_self_type, object);
                if let Some(body) = object.body(t) {
                    for dangling in body.dangling_modifier_lists(t).collect::<Vec<_>>() {
                        declarations.push(b.build_error_non_local_declaration_for_dangling_modifier_list(dangling));
                    }
                }
                b.set_decl(
                    decl_id,
                    Decl {
                        source: object_source,
                        name: *names::ANONYMOUS_,
                        origin: DeclOrigin::Source,
                        modifiers: Modifiers(Modifiers::LOCAL | Modifiers::FINAL),
                        annotations: annotations.into(),
                        kind: DeclKind::AnonymousObject(Box::new(ClassDecl {
                            class_id: anonymous_id,
                            class_kind: ClassKind::Class,
                            type_parameters: type_parameters.clone(),
                            outer_type_parameters,
                            context_parameters: Vec::new(),
                            super_types: super_types.super_types,
                            declarations,
                            companion: None,
                            delegate_fields: super_types.delegate_fields,
                            is_local: true,
                        })),
                    },
                );
            });
            b.expr(source, ExprKind::AnonymousObject(decl_id))
        })
    }

    /// `visitTypeAlias`.
    pub(crate) fn visit_type_alias(&mut self, type_alias: KtTypeAlias) -> DeclId {
        let t = self.t;
        let is_expect = type_alias.has_expect_modifier(t) || self.ctx.container_is_expect;
        let name = safe_name(type_alias.name(t));
        let is_companion_block_member = self.is_directly_inside_companion_block();
        self.with_child_class_name(name, is_expect, false, |b| {
            b.with_container(false, |b| {
                let source = b.src(type_alias.0);
                let is_local = b.ctx.in_local_context;
                let mut modifiers = b.mods(type_alias);
                if is_local {
                    modifiers.set(Modifiers::LOCAL);
                }
                if is_expect {
                    modifiers.set(Modifiers::EXPECT);
                }
                if is_companion_block_member {
                    modifiers.set(Modifiers::IN_COMPANION_BLOCK);
                }
                let expanded = b.to_fir_or_error_type(type_alias.type_reference(t));
                let annotations = b.extract_annotations(type_alias);
                let type_parameters = b.convert_type_parameters(type_alias);
                let outer_type_parameters = if modifiers.has(Modifiers::INNER) || is_local { b.append_outer_type_parameters(false) } else { Vec::new() };
                b.decl(Decl {
                    source,
                    name,
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations: annotations.into(),
                    kind: DeclKind::TypeAlias { type_parameters, outer_type_parameters, expanded, is_local },
                })
            })
        })
    }

    /// `buildAnonymousInitializer`.
    fn build_anonymous_initializer(&mut self, initializer: KtAnonymousInitializer) -> DeclId {
        let t = self.t;
        self.with_container(false, |b| {
            let source = b.src(initializer.0);
            let body = b.with_body(|b| b.with_forced_local_context(|b| b.to_fir_block(initializer.body(t).map(|e| e.0))));
            let annotations = b.extract_annotations(initializer);
            b.decl(Decl {
                source,
                name: *names::INIT_,
                origin: DeclOrigin::Source,
                modifiers: Modifiers::default(),
                annotations: annotations.into(),
                kind: DeclKind::AnonymousInitializer { body: Some(body) },
            })
        })
    }

    /// `buildErrorNonLocalDeclarationForDanglingModifierList`.
    fn build_error_non_local_declaration_for_dangling_modifier_list(&mut self, modifier_list: KtModifierList) -> DeclId {
        let t = self.t;
        let source = self.fake(modifier_list.0, Desugaring::DanglingModifierList);
        let (annotations, context_parameters) = self.with_container(false, |b| {
            let annotations = b.convert_annotation_entries(&modifier_list.annotation_entries(t));
            let context_parameters = b.add_context_parameters(modifier_list.context_parameter_lists(t).collect());
            (annotations, context_parameters)
        });
        self.decl(Decl {
            source,
            name: *names::NO_NAME_PROVIDED_,
            origin: DeclOrigin::Source,
            modifiers: Modifiers::default(),
            annotations: annotations.into(),
            kind: DeclKind::DanglingModifierList { context_parameters },
        })
    }

    // ======================================================================= generated members

    /// `DataClassMembersGenerator.generate()`.
    fn generate_data_class_members(
        &mut self,
        declarations: &mut Vec<DeclId>,
        source_node: NodeId,
        class_kind: ClassKind,
        primary_constructor: DeclId,
        zipped: &[(KtParameter, DeclId)],
    ) {
        if class_kind == ClassKind::Object {
            return;
        }
        let t = self.t;
        let is_local = matches!(&self.d(primary_constructor).kind, DeclKind::Constructor(c) if c.is_local);
        // `generateComponentFunctions`
        let mut component_index = 1;
        for (source_param, property) in zipped {
            let name = Name::new(&format!("component{component_index}"));
            component_index += 1;
            let component_source = self.fake(source_param.0, Desugaring::DataClassComponentFunction);
            let (property_type, visibility) = match &self.d(*property).kind {
                DeclKind::Property(p) => (p.return_type, self.d(*property).modifiers.0 & VISIBILITY_BITS),
                _ => continue,
            };
            let return_type = self.copy_type_ref(self.type_loc(property_type), Some(Desugaring::DataClassComponentFunction));
            let f = self.decl(Decl {
                source: component_source,
                name,
                origin: DeclOrigin::DataClassMember,
                modifiers: Modifiers(visibility | Modifiers::FINAL | Modifiers::OPERATOR),
                annotations: Vec::new().into(),
                kind: DeclKind::Function(FunctionDecl {
                    type_parameters: Vec::new().into(),
                    receiver: None,
                    context_parameters: Vec::new().into(),
                    value_parameters: Vec::new().into(),
                    return_type,
                    body: None,
                    has_expression_body: false,
                    is_local,
                    contract: None,
                }),
            });
            if let DeclKind::Property(p) = &mut self.d_mut(*property).kind {
                p.component_function = Some(f);
            }
            declarations.push(f);
        }
        // `createDataClassCopyFunction`
        let copy_source = self.fake(source_node, Desugaring::DataClassCopyFunction);
        let constructor_return = match &self.d(primary_constructor).kind {
            DeclKind::Constructor(c) => c.return_type,
            _ => self.implicit_type(),
        };
        let return_type = self.copy_type_ref(self.type_loc(constructor_return), Some(Desugaring::DataClassCopyFunction));
        let mut value_parameters = Vec::new();
        for (kt_parameter, property) in zipped {
            let property_name = self.d(*property).name;
            let parameter_source = self.fake(kt_parameter.0, Desugaring::DataClassCopyFunctionParameter);
            let property_type = match &self.d(*property).kind {
                DeclKind::Property(p) => p.return_type,
                _ => continue,
            };
            let type_ref = self.copy_type_ref(self.type_loc(property_type), Some(Desugaring::DataClassCopyFunctionParameter));
            let property_loc = self.loc(*property);
            let default_value = self.with_body(|b| {
                let target = b.decl_ref(property_loc);
                b.expr(
                    parameter_source,
                    ExprKind::QualifiedAccess {
                        callee: Reference::Resolved { name: property_name, target, source: parameter_source },
                        explicit_receiver: None,
                        type_arguments: Vec::new().into(), resolved: None
                    },
                )
            });
            let annotations: Vec<ExprId> = self
                .extract_annotations(*kt_parameter)
                .into_iter()
                .filter(|a| self.use_site_target_of(*a).map_or(true, applies_to_primary_constructor_parameter))
                .collect();
            for a in &annotations {
                if let ExprKind::AnnotationCall { use_site_target, .. } = &mut self.e_mut(*a).kind {
                    *use_site_target = None;
                }
            }
            value_parameters.push(self.decl(Decl {
                source: parameter_source,
                name: property_name,
                origin: DeclOrigin::DataClassMember,
                modifiers: Modifiers::default(),
                annotations: annotations.into(),
                kind: DeclKind::ValueParameter(ValueParameterDecl {
                    type_ref,
                    default_value: Some(default_value),
                    is_vararg: kt_parameter.is_var_arg(t),
                    is_crossinline: false,
                    is_noinline: false,
                    kind: ValueParameterKind::Regular,
                    val_or_var: None,
                }),
            }));
        }
        let copy = self.decl(Decl {
            source: copy_source,
            name: *names::COPY,
            origin: DeclOrigin::DataClassMember,
            modifiers: Modifiers(Modifiers::FINAL),
            annotations: Vec::new().into(),
            kind: DeclKind::Function(FunctionDecl {
                type_parameters: Vec::new().into(),
                receiver: None,
                context_parameters: Vec::new().into(),
                value_parameters: value_parameters.into(),
                return_type,
                body: None,
                has_expression_body: false,
                is_local,
                contract: None,
            }),
        });
        declarations.push(copy);
    }

    /// `generateValuesFunction`, `generateValueOfFunction`, `generateEntriesGetter`.
    fn generate_enum_members(&mut self, declarations: &mut Vec<DeclId>, class_source: Source, class_id: ClassId, make_expect: bool, is_local: bool) {
        let mut modifiers = Modifiers(Modifiers::PUBLIC | Modifiers::FINAL | Modifiers::STATIC);
        if make_expect {
            modifiers.set(Modifiers::EXPECT);
        }
        let class_type = |b: &mut Builder<'_>, kind: Desugaring| b.type_ref(class_source.with_kind(kind), TypeRefKind::Generated { class: class_id, args: smallvec![] });
        // values(): Array<E>
        let element = self.type_ref(Source::NONE, TypeRefKind::Generated { class: class_id, args: smallvec![] });
        let values_return = self.type_ref(
            class_source.with_kind(Desugaring::EnumValuesFunctionReturnType),
            TypeRefKind::Generated { class: self.builtins.array, args: smallvec![element] },
        );
        let values_body = self.with_body(|b| b.block(Source::NONE, Vec::new()));
        declarations.push(self.decl(Decl {
            source: class_source.with_kind(Desugaring::EnumValuesFunction),
            name: *names::VALUES,
            origin: DeclOrigin::Source,
            modifiers,
            annotations: Vec::new().into(),
            kind: DeclKind::Function(FunctionDecl {
                type_parameters: Vec::new().into(),
                receiver: None,
                context_parameters: Vec::new().into(),
                value_parameters: Vec::new().into(),
                return_type: values_return,
                body: Some(values_body),
                has_expression_body: false,
                is_local,
                contract: None,
            }),
        }));
        // valueOf(value: String): E
        let value_of_return = class_type(self, Desugaring::EnumValueOfFunctionReturnType);
        let string_type = self.type_ref(
            class_source.with_kind(Desugaring::EnumValueOfFunctionParameterType),
            TypeRefKind::Generated { class: self.builtins.string, args: smallvec![] },
        );
        let parameter = self.decl(Decl {
            source: class_source.with_kind(Desugaring::EnumValueOfFunctionParameter),
            name: *names::DEFAULT_VALUE_PARAMETER,
            origin: DeclOrigin::Source,
            modifiers: Modifiers::default(),
            annotations: Vec::new().into(),
            kind: DeclKind::ValueParameter(ValueParameterDecl {
                type_ref: string_type,
                default_value: None,
                is_vararg: false,
                is_crossinline: false,
                is_noinline: false,
                kind: ValueParameterKind::Regular,
                val_or_var: None,
            }),
        });
        let value_of_body = self.with_body(|b| b.block(Source::NONE, Vec::new()));
        declarations.push(self.decl(Decl {
            source: class_source.with_kind(Desugaring::EnumValueOfFunction),
            name: *names::VALUE_OF,
            origin: DeclOrigin::Source,
            modifiers,
            annotations: Vec::new().into(),
            kind: DeclKind::Function(FunctionDecl {
                type_parameters: Vec::new().into(),
                receiver: None,
                context_parameters: Vec::new().into(),
                value_parameters: vec![parameter].into(),
                return_type: value_of_return,
                body: Some(value_of_body),
                has_expression_body: false,
                is_local,
                contract: None,
            }),
        }));
        // entries: EnumEntries<E>
        let element = self.type_ref(Source::NONE, TypeRefKind::Generated { class: class_id, args: smallvec![] });
        let entries_type = self.type_ref(
            class_source.with_kind(Desugaring::EnumEntriesPropertyReturnType),
            TypeRefKind::Generated { class: self.builtins.enum_entries, args: smallvec![element] },
        );
        let getter_type = self.copy_type_ref(self.type_loc(entries_type), Some(Desugaring::EnumEntriesPropertyGetterReturnType));
        let getter = self.default_getter(
            class_source.with_kind(Desugaring::EnumEntriesPropertyGetter),
            getter_type,
            Modifiers(Modifiers::PUBLIC | Modifiers::FINAL | Modifiers::STATIC),
            Vec::new(),
        );
        let mut property = local_property(entries_type, None, false);
        property.is_local = is_local;
        property.getter = Some(getter);
        declarations.push(self.decl(Decl {
            source: class_source.with_kind(Desugaring::EnumEntriesProperty),
            name: *names::ENTRIES,
            origin: DeclOrigin::Source,
            modifiers,
            annotations: Vec::new().into(),
            kind: DeclKind::Property(property),
        }));
    }

    // ======================================================================= functions

    /// `visitNamedFunction`.
    pub(crate) fn visit_named_function(&mut self, function: KtNamedFunction) -> Fir {
        let t = self.t;
        let is_anonymous_function = function.is_anonymous(t);
        let is_local_function = function.is_local(t);
        let is_companion_block_member = self.is_directly_inside_companion_block();
        let decl_id = self.reserve_decl();
        self.with_container(is_local_function, |b| {
            let return_type = if function.has_block_body(t) {
                b.to_fir_or_unit_type(function.type_reference(t))
            } else {
                b.to_fir_or_implicit_type(function.type_reference(t))
            };
            let receiver = function.receiver_type_reference(t).map(|r| b.create_receiver_parameter(r));
            let name = safe_name(function.name(t));
            let mut modifiers = b.mods(function);
            let label;
            let label_name;
            if is_anonymous_function {
                label = b.ctx.get_last_label(function.0);
                label_name = label.map(|l| l.name).or_else(|| b.ctx.callee_names_for_lambda.last().copied().flatten());
                if b.ctx.container_is_expect {
                    modifiers.set(Modifiers::EXPECT);
                }
            } else {
                label = None;
                label_name = b.ctx.get_last_label(function.0).map(|l| l.name).or_else(|| (!name.is_special()).then_some(name));
                if is_local_function {
                    modifiers.set(Modifiers::LOCAL);
                }
                if b.ctx.container_is_expect {
                    modifiers.set(Modifiers::EXPECT);
                }
                if modifiers.has(Modifiers::COMPANION) || is_companion_block_member {
                    modifiers.set(Modifiers::STATIC);
                }
            }
            let source = b.src(function.0);
            let target = FunctionTarget { label_name, is_lambda: false, is_anonymous: is_anonymous_function, decl: b.loc(decl_id) };
            b.ctx.fir_function_targets.push(target);
            let annotations = b.extract_annotations(function);
            let type_parameters = b.convert_type_parameters(function);
            let context_parameters = b.add_context_parameters(function.context_parameter_lists(t));
            let declaration_kind = if is_anonymous_function { ValueParameterDeclaration::Lambda } else { ValueParameterDeclaration::Function };
            let params = function.value_parameters(t);
            let value_parameters: Vec<DeclId> = params.into_iter().map(|p| b.to_fir_value_parameter(p, None, declaration_kind, Vec::new())).collect();
            let (body, contract) = b.with_captured_type_parameters(true, &type_parameters.clone(), |b| {
                let outer_contract = b.obtain_contract_description(function.contract_description(t));
                let (body, inner_contract) = b.with_forced_local_context(|b| b.build_fir_body(function.0));
                (body, outer_contract.or(inner_contract))
            });
            b.ctx.fir_function_targets.pop();
            let has_expression_body = body.is_some() && !function.has_block_body(t);
            let kind = if is_anonymous_function {
                DeclKind::AnonymousFunction(AnonymousFunctionDecl {
                    is_lambda: false,
                    label,
                    receiver,
                    context_parameters: context_parameters.into(),
                    value_parameters: value_parameters.into(),
                    has_explicit_parameter_list: true,
                    return_type,
                    type_parameters: type_parameters.into(),
                    body,
                    has_expression_body,
                    contract: contract.map(Box::new),
                    is_trailing_lambda_on_new_line: false,
                    resolved: None
                })
            } else {
                DeclKind::Function(FunctionDecl {
                    type_parameters: type_parameters.into(),
                    receiver,
                    context_parameters: context_parameters.into(),
                    value_parameters: value_parameters.into(),
                    return_type,
                    body,
                    has_expression_body,
                    is_local: b.ctx.in_local_context,
                    contract: contract.map(Box::new),
                })
            };
            b.set_decl(decl_id, Decl { source, name, origin: DeclOrigin::Source, modifiers, annotations: annotations.into(), kind });
            if is_anonymous_function {
                Fir::Expr(b.expr(source, ExprKind::AnonymousFunction(decl_id)))
            } else {
                Fir::Decl(decl_id)
            }
        })
    }

    /// `obtainContractDescription`: `contract [effects]`.
    fn obtain_contract_description(&mut self, list: Option<KtContractEffectList>) -> Option<ContractDescription> {
        let t = self.t;
        let list = list?;
        let source = self.src(list.0);
        let effects = list
            .contract_effects(t)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|effect| {
                self.with_body(|b| match effect.expression(t).and_then(|e| b.convert_element(e.0)) {
                    Some(Fir::Expr(e)) => e,
                    _ => {
                        let s = b.src(effect.0);
                        b.error_expr(s, Diagnostic::syntax("Incorrect contract effect"))
                    }
                })
            })
            .collect();
        Some(ContractDescription::Raw { source, effects })
    }

    /// `KtDeclarationWithBody.buildFirBody()` for functions, accessors and secondary
    /// constructors.
    pub(crate) fn build_fir_body(&mut self, declaration: NodeId) -> (Option<Code>, Option<ContractDescription>) {
        let t = self.t;
        let (body_expression, has_block_body, has_contract_effect_list, may_have_contract) = match t.kind(declaration) {
            FUN => {
                let f = KtNamedFunction(declaration);
                (f.body_expression(t), f.has_block_body(t), f.contract_description(t).is_some(), f.may_have_contract(t))
            }
            PROPERTY_ACCESSOR => {
                let a = KtPropertyAccessor(declaration);
                (a.body_expression(t), a.has_block_body(t), a.contract_description(t).is_some(), a.may_have_contract(t))
            }
            SECONDARY_CONSTRUCTOR => {
                let c = KtSecondaryConstructor(declaration);
                (c.body_expression(t).map(|b| KtExpression(b.0)), true, c.contract_description(t).is_some(), c.may_have_contract(t))
            }
            _ => (None, true, false, false),
        };
        let Some(body_expression) = body_expression else { return (None, None) };
        if !has_block_body {
            let code = self.with_body(|b| {
                let result = b.to_fir_expression(Some(body_expression.0), "Function has no body (but should)", declaration);
                let source = b.e(result).source;
                let ret = b.to_return(result, source, None, false);
                b.single_expression_block(Fir::Expr(ret))
            });
            return (Some(code), None);
        }
        let Some(block) = KtBlockExpression::cast(t, body_expression.0) else { return (None, None) };
        let code = self.with_body(|b| b.visit_block_expression(block));
        let contract = if !has_contract_effect_list && may_have_contract {
            let diagnostic = if !is_call_the_first_statement(t, block.0) {
                Some(DiagnosticKind::ContractShouldBeFirstStatement)
            } else if function_call_has_label(t, block.0) {
                Some(DiagnosticKind::ContractMayNotHaveLabel)
            } else {
                None
            };
            self.process_legacy_contract_description(code, diagnostic)
        } else {
            None
        };
        (Some(code), contract)
    }

    /// `processLegacyContractDescription`.
    fn process_legacy_contract_description(&mut self, code: Code, diagnostic: Option<DiagnosticKind>) -> Option<ContractDescription> {
        let arena = self.arena_ref(ArenaKey::Body(code.body));
        let ExprKind::Block { statements } = &arena.exprs[code.root.idx()].kind else { return None };
        let Some(Stmt::Expr(first)) = statements.first().copied() else { return None };
        if !is_contract_block_fir_check(arena, first) {
            return None;
        }
        Some(ContractDescription::LegacyRaw { contract_call: first, diagnostic })
    }

    /// `visitLambdaExpression`.
    pub(crate) fn visit_lambda_expression(&mut self, expression: KtLambdaExpression) -> ExprId {
        let t = self.t;
        let expression_source = self.src(expression.0);
        let Some(literal) = expression.function_literal(t) else {
            return self.error_expr(expression_source, Diagnostic::syntax("Lambda has no function literal"));
        };
        let literal_source = self.src(literal.0);
        let decl_id = self.reserve_decl();
        let return_type = self.implicit_type();
        let receiver_type = self.implicit_type();
        let receiver = ReceiverParameter { type_ref: receiver_type, source: literal_source.with_kind(Desugaring::ReceiverFromType), annotations: Vec::new().into() };
        let mut destructuring_variables = Vec::new();
        let mut value_parameters = Vec::new();
        for value_parameter in literal.value_parameters(t) {
            match value_parameter.destructuring_declaration(t) {
                Some(multi_declaration) => {
                    let type_ref = b_type(self, value_parameter);
                    let source = self.src(value_parameter.0);
                    let multi_parameter = self.decl(Decl {
                        source,
                        name: *names::DESTRUCT_,
                        origin: DeclOrigin::Source,
                        modifiers: Modifiers::default(),
                        annotations: Vec::new().into(),
                        kind: DeclKind::ValueParameter(ValueParameterDecl {
                            type_ref,
                            default_value: None,
                            is_vararg: false,
                            is_crossinline: false,
                            is_noinline: false,
                            kind: ValueParameterKind::Regular,
                            val_or_var: None,
                        }),
                    });
                    let container = self.loc(multi_parameter);
                    self.add_destructuring_variables(&mut destructuring_variables, multi_declaration, container, false, true, false, false);
                    value_parameters.push(multi_parameter);
                }
                None => {
                    let type_ref = b_type(self, value_parameter);
                    value_parameters.push(self.to_fir_value_parameter(value_parameter, Some(type_ref), ValueParameterDeclaration::Lambda, Vec::new()));
                }
            }
        }
        let label = self.ctx.get_last_label(expression.0).or_else(|| {
            self.ctx
                .callee_names_for_lambda
                .last()
                .copied()
                .flatten()
                .map(|name| Label { name, source: expression_source.with_kind(Desugaring::GeneratedLambdaLabel) })
        });
        let target = FunctionTarget { label_name: label.map(|l| l.name), is_lambda: true, is_anonymous: true, decl: self.loc(decl_id) };
        self.ctx.fir_function_targets.push(target);
        let kt_body = literal.body_expression(t);
        let body = self.with_body(|b| {
            b.with_forced_local_context(|b| match kt_body {
                None => {
                    let error = b.error_expr(literal_source, Diagnostic::syntax("Lambda has no body"));
                    let source = b.e(error).source;
                    let ret = b.to_return(error, source, None, false);
                    b.single_expression_block(Fir::Expr(ret))
                }
                Some(kt_body) => {
                    let kind = (!destructuring_variables.is_empty()).then_some(Desugaring::LambdaDestructuringBlock);
                    let (source, mut statements) = b.configure_block_without_building(kt_body, kind);
                    if statements.is_empty() {
                        let unit = b.unit_expression(expression_source.with_kind(Desugaring::ImplicitUnitForEmptyLambda));
                        let target = b.function_target_ref(target);
                        let ret = b.expr(
                            expression_source.with_kind(Desugaring::ImplicitReturnFromExpressionBody),
                            ExprKind::Return { target, result: unit },
                        );
                        statements.push(Stmt::Expr(ret));
                    }
                    let body_block = b.block(source, statements);
                    if destructuring_variables.is_empty() {
                        body_block
                    } else {
                        let mut statements = destructuring_variables.clone();
                        statements.push(Stmt::Expr(body_block));
                        b.block(source.real_element(), statements)
                    }
                }
            })
        });
        self.ctx.fir_function_targets.pop();
        let has_explicit_parameter_list = literal.arrow(t).is_some();
        self.set_decl(
            decl_id,
            Decl {
                source: literal_source,
                name: *names::ANONYMOUS_,
                origin: DeclOrigin::Source,
                modifiers: Modifiers::default(),
                annotations: Vec::new().into(),
                kind: DeclKind::AnonymousFunction(AnonymousFunctionDecl {
                    is_lambda: true,
                    label,
                    receiver: Some(receiver),
                    context_parameters: Vec::new().into(),
                    value_parameters: value_parameters.into(),
                    has_explicit_parameter_list,
                    return_type,
                    type_parameters: Vec::new().into(),
                    body: Some(body),
                    has_expression_body: false,
                    contract: None,
                    is_trailing_lambda_on_new_line: is_trailing_lambda_on_new_line(t, expression.0),
                    resolved: None
                }),
            },
        );
        self.expr(expression_source, ExprKind::AnonymousFunction(decl_id))
    }

    /// `createReceiverParameter`: receiver-targeted annotations move from the type to the
    /// receiver.
    pub(crate) fn create_receiver_parameter(&mut self, type_reference: KtTypeReference) -> ReceiverParameter {
        let type_ref = self.with_container(false, |b| b.to_fir_type(type_reference));
        let source = self.tr(type_ref).source.with_kind(Desugaring::ReceiverFromType);
        let all = self.tr(type_ref).annotations.clone();
        let annotations = self.filter_use_site_target(&all, AnnotationUseSiteTarget::Receiver);
        let remaining: Vec<ExprId> = all.into_iter().filter(|a| self.use_site_target_of(*a) != Some(AnnotationUseSiteTarget::Receiver)).collect();
        self.arena.type_refs[type_ref.idx()].annotations = remaining.into();
        ReceiverParameter { type_ref, source, annotations: annotations.into() }
    }

    // ======================================================================= parameters

    /// `convertValueParameterName`.
    pub(crate) fn convert_value_parameter_name(&self, parameter: KtParameter, declaration: ValueParameterDeclaration) -> Name {
        let t = self.t;
        let safe = safe_name(parameter.name(t));
        match declaration {
            ValueParameterDeclaration::Lambda if parameter.name_identifier(t).is_some_and(|i| t.node_text(i) == "_") => {
                *names::UNDERSCORE_FOR_UNUSED_VAR
            }
            ValueParameterDeclaration::Catch | ValueParameterDeclaration::ContextParameter if safe.as_str() == "_" => {
                *names::UNDERSCORE_FOR_UNUSED_VAR
            }
            _ => safe,
        }
    }

    /// `KtParameter.toFirValueParameter`.
    pub(crate) fn to_fir_value_parameter(
        &mut self,
        parameter: KtParameter,
        default_type_ref: Option<TypeRefId>,
        declaration: ValueParameterDeclaration,
        additional_annotations: Vec<ExprId>,
    ) -> DeclId {
        let t = self.t;
        let name = self.convert_value_parameter_name(parameter, declaration);
        let parameter_source = self.src(parameter.0);
        let is_vararg = parameter.is_var_arg(t);
        let (type_ref, mut annotations) = self.with_container(!declaration.is_annotation_owner(), |b| {
            let type_ref = match (parameter.type_reference(t), default_type_ref) {
                (Some(r), _) => b.to_fir_type(r),
                (None, Some(d)) => d,
                (None, None) if declaration.should_explicit_parameter_type_be_present() => b.create_no_type_for_parameter_type_ref(parameter_source),
                (None, None) => b.implicit_type(),
            };
            let is_from_primary_constructor = declaration == ValueParameterDeclaration::PrimaryConstructor;
            let annotations: Vec<ExprId> = b
                .extract_annotations(parameter)
                .into_iter()
                .filter(|a| !is_from_primary_constructor || b.use_site_target_of(*a).map_or(true, applies_to_primary_constructor_parameter))
                .collect();
            (type_ref, annotations)
        });
        let default_value = if parameter.has_default_value(t) {
            if declaration == ValueParameterDeclaration::ContextParameter {
                let source = self.fake(parameter.0, Desugaring::ContextParameterDefaultValue);
                Some(self.with_body(|b| {
                    b.error_expr(source, Diagnostic::new(DiagnosticKind::ContextParameterWithDefaultValue, "Context parameters cannot have default values"))
                }))
            } else {
                let default = parameter.default_value(t).map(|e| e.0);
                Some(self.with_body(|b| b.to_fir_expression(default, "Should have default value", parameter.0)))
            }
        } else {
            None
        };
        annotations.extend(additional_annotations);
        let mut modifiers = self.mods(parameter);
        modifiers.0 &= Modifiers::VARARG | Modifiers::CROSSINLINE | Modifiers::NOINLINE;
        let val_or_var = (declaration == ValueParameterDeclaration::PrimaryConstructor && parameter.has_val_or_var(t)).then(|| parameter.is_mutable(t));
        self.decl(Decl {
            source: parameter_source,
            name,
            origin: DeclOrigin::Source,
            modifiers,
            annotations: annotations.into(),
            kind: DeclKind::ValueParameter(ValueParameterDecl {
                type_ref,
                default_value,
                is_vararg,
                is_crossinline: parameter.has_modifier(t, CROSSINLINE_KEYWORD),
                is_noinline: parameter.has_modifier(t, NOINLINE_KEYWORD),
                kind: if declaration == ValueParameterDeclaration::ContextParameter {
                    ValueParameterKind::ContextParameter
                } else {
                    ValueParameterKind::Regular
                },
                val_or_var,
            }),
        })
    }

    /// `addContextParameters`.
    pub(crate) fn add_context_parameters(&mut self, lists: Vec<KtContextParameterList>) -> Vec<DeclId> {
        let t = self.t;
        let mut out = Vec::new();
        for list in lists {
            for parameter in list.context_parameters(t).collect::<Vec<_>>() {
                out.push(self.to_fir_value_parameter(parameter, None, ValueParameterDeclaration::ContextParameter, Vec::new()));
            }
            for receiver in list.context_receivers(t).collect::<Vec<_>>() {
                let source = self.src(receiver.0);
                let name = receiver
                    .label_name(t)
                    .or_else(|| receiver.type_reference(t).and_then(|r| r.name_for_receiver_label(t)))
                    .map(Name::identifier)
                    .unwrap_or(*names::UNDERSCORE_FOR_UNUSED_VAR);
                let type_ref = self.with_container(false, |b| b.to_fir_or_error_type(receiver.type_reference(t)));
                out.push(self.decl(Decl {
                    source,
                    name,
                    origin: DeclOrigin::Source,
                    modifiers: Modifiers::default(),
                    annotations: Vec::new().into(),
                    kind: DeclKind::ValueParameter(ValueParameterDecl {
                        type_ref,
                        default_value: None,
                        is_vararg: false,
                        is_crossinline: false,
                        is_noinline: false,
                        kind: ValueParameterKind::LegacyContextReceiver,
                        val_or_var: None,
                    }),
                }));
            }
        }
        out
    }

    /// `KtParameter.toFirProperty(firParameter)`: property of a `val`/`var` constructor
    /// parameter.
    fn parameter_to_fir_property(&mut self, parameter: KtParameter, fir_parameter: DeclId) -> DeclId {
        let t = self.t;
        let mut modifiers = self.mods(parameter);
        modifiers.0 &= !(Modifiers::VARARG | Modifiers::CROSSINLINE | Modifiers::NOINLINE);
        if self.ctx.container_is_expect {
            modifiers.set(Modifiers::EXPECT);
        }
        let property_name = safe_name(parameter.name(t));
        let is_mutable = parameter.is_mutable(t);
        self.with_container(false, |b| {
            let property_source = b.fake(parameter.0, Desugaring::PropertyFromParameter);
            let parameter_annotations = b.extract_annotations(parameter);
            let parameter_type = match &b.d(fir_parameter).kind {
                DeclKind::ValueParameter(p) => p.type_ref,
                _ => b.implicit_type(),
            };
            let return_type = b.copy_type_ref(b.type_loc(parameter_type), Some(Desugaring::PropertyFromParameter));
            let parameter_loc = b.loc(fir_parameter);
            let parameter_name = b.d(fir_parameter).name;
            let initializer = b.with_body(|b| {
                let target = b.decl_ref(parameter_loc);
                b.expr(
                    property_source,
                    ExprKind::QualifiedAccess {
                        callee: Reference::Resolved { name: parameter_name, target, source: property_source },
                        explicit_receiver: None,
                        type_arguments: Vec::new().into(), resolved: None
                    },
                )
            });
            let field_annotations: Vec<ExprId> = parameter_annotations
                .iter()
                .copied()
                .filter(|a| matches!(b.use_site_target_of(*a), Some(AnnotationUseSiteTarget::Field) | Some(AnnotationUseSiteTarget::PropertyDelegateField)))
                .collect();
            let backing_type = b.copy_type_ref(b.type_loc(return_type), Some(Desugaring::DefaultAccessorBackingField));
            let backing_field = b.decl(Decl {
                source: property_source.with_kind(Desugaring::DefaultAccessorBackingField),
                name: *names::BACKING_FIELD,
                origin: DeclOrigin::Source,
                modifiers: Modifiers(modifiers.0 & !Modifiers::LATEINIT),
                annotations: field_annotations.into(),
                kind: DeclKind::BackingField { type_ref: backing_type, initializer: None, is_var: is_mutable, is_default: true },
            });
            let accessor_modifiers = Modifiers(modifiers.0 & (VISIBILITY_BITS | MODALITY_BITS | Modifiers::INLINE));
            let getter_type = b.copy_type_ref(b.type_loc(return_type), Some(Desugaring::DefaultAccessorGetter));
            let getter_annotations = b.filter_use_site_target(&parameter_annotations, AnnotationUseSiteTarget::PropertyGetter);
            let getter = b.default_getter(property_source.with_kind(Desugaring::DefaultAccessorGetter), getter_type, accessor_modifiers, getter_annotations);
            let setter = if is_mutable {
                let setter_type = b.copy_type_ref(b.type_loc(return_type), Some(Desugaring::DefaultAccessorSetter));
                let parameter_annotations_ = b.filter_use_site_target(&parameter_annotations, AnnotationUseSiteTarget::SetterParameter);
                let setter_annotations = b.filter_use_site_target(&parameter_annotations, AnnotationUseSiteTarget::PropertySetter);
                Some(b.default_setter(
                    property_source.with_kind(Desugaring::DefaultAccessorSetter),
                    setter_type,
                    None,
                    accessor_modifiers,
                    setter_annotations,
                    parameter_annotations_,
                ))
            } else {
                None
            };
            let annotations: Vec<ExprId> = parameter_annotations
                .iter()
                .copied()
                .filter(|a| {
                    let target = b.use_site_target_of(*a);
                    target.is_none()
                        || target == Some(AnnotationUseSiteTarget::Property)
                        || target == Some(AnnotationUseSiteTarget::All)
                        || (!is_mutable
                            && matches!(target, Some(AnnotationUseSiteTarget::SetterParameter) | Some(AnnotationUseSiteTarget::PropertySetter)))
                })
                .collect();
            let mut property = local_property(return_type, Some(initializer), is_mutable);
            property.is_local = b.ctx.in_local_context;
            property.getter = Some(getter);
            property.setter = setter;
            property.backing_field = Some(backing_field);
            property.from_parameter = Some(fir_parameter);
            b.decl(Decl {
                source: property_source,
                name: property_name,
                origin: DeclOrigin::Source,
                modifiers,
                annotations: annotations.into(),
                kind: DeclKind::Property(property),
            })
        })
    }

    // ======================================================================= properties

    pub(crate) fn visit_property(&mut self, property: KtProperty) -> DeclId {
        self.to_fir_property(property, false)
    }

    /// `KtDeclarationWithInitializer.toInitializerExpression()`.
    pub(crate) fn to_initializer_expression(&mut self, initializer: Option<KtExpression>, owner: NodeId) -> Option<Code> {
        let initializer = initializer?;
        self.ctx.callee_names_for_lambda.push(None);
        let code = self.with_body(|b| {
            b.with_forced_local_context(|b| b.to_fir_expression(Some(initializer.0), "Should have initializer", owner))
        });
        self.ctx.callee_names_for_lambda.pop();
        Some(code)
    }

    /// `KtProperty.toFirProperty`.
    pub(crate) fn to_fir_property(&mut self, property: KtProperty, has_owner_class: bool) -> DeclId {
        let t = self.t;
        let is_local = property.is_local(t);
        let property_name = if is_local && property.is_single_underscore(t) { *names::UNDERSCORE_FOR_UNUSED_VAR } else { safe_name(property.name(t)) };
        let is_companion_block_member = self.is_directly_inside_companion_block();
        let is_static = property.has_modifier(t, COMPANION_KEYWORD) || is_companion_block_member;
        let decl_id = self.reserve_decl();
        self.d_mut(decl_id).name = property_name;
        self.with_container(is_local, |b| {
            let property_type = b.to_fir_or_implicit_type(property.type_reference(t));
            let is_var = property.is_var(t);
            let property_initializer = b.to_initializer_expression(property.initializer(t), property.0);
            let property_source = b.src(property.0);
            let receiver = property.receiver_type_reference(t).map(|r| b.create_receiver_parameter(r));
            let property_annotations = b.extract_annotations(property);
            let mut modifiers = b.mods(property);
            let mut fir = local_property(property_type, property_initializer, is_var);
            fir.receiver = receiver;
            // `KtProperty.isLocal` also holds outside a local context: a `val` of a block in a
            // class header (a delegation expression, a super constructor argument).
            fir.is_local = b.ctx.in_local_context || is_local;
            let this_loc = b.loc(decl_id);
            let mut delegate = None;
            if is_local {
                fir.type_parameters = b.convert_type_parameters(property).into();
                fir.backing_field = Some(b.to_fir_backing_field(property.field_declaration(t), property, property_type, Vec::new(), false));
                modifiers.0 &= Modifiers::LATEINIT;
                modifiers.set(Modifiers::LOCAL);
                modifiers.set(Modifiers::FINAL);
                b.d_mut(decl_id).kind = DeclKind::Property(fir.clone());
                if property.has_delegate(t) {
                    let delegate_expression = property.delegate_expression(t).map(|e| e.0);
                    let code = b.with_body(|b| {
                        let expression = b.to_fir_expression(delegate_expression, "Incorrect delegate expression", property.0);
                        let source = match b.e(expression).source {
                            s if !s.node.is_none() => s.with_kind(Desugaring::WrappedDelegate),
                            _ => property.delegate(t).map(|d| b.fake(d.0, Desugaring::WrappedDelegate)).unwrap_or(Source::NONE),
                        };
                        b.build_wrapped_delegate(expression, source, this_loc, false, false)
                    });
                    delegate = Some(code);
                }
            } else {
                fir.type_parameters = b.convert_type_parameters(property).into();
                let type_parameters = fir.type_parameters.clone();
                b.with_captured_type_parameters(true, &type_parameters, |b| {
                    let field_annotations: Vec<ExprId> = property_annotations
                        .iter()
                        .copied()
                        .filter(|a| matches!(b.use_site_target_of(*a), Some(AnnotationUseSiteTarget::Field) | Some(AnnotationUseSiteTarget::PropertyDelegateField)))
                        .collect();
                    fir.backing_field = Some(b.to_fir_backing_field(property.field_declaration(t), property, property_type, field_annotations, is_static));
                    let getter_annotations = b.filter_use_site_target(&property_annotations, AnnotationUseSiteTarget::PropertyGetter);
                    fir.getter = b.to_fir_property_accessor(property.getter(t), property, property_type, true, getter_annotations, Vec::new(), is_companion_block_member);
                    let setter_annotations = b.filter_use_site_target(&property_annotations, AnnotationUseSiteTarget::PropertySetter);
                    let setter_parameter_annotations = b.filter_use_site_target(&property_annotations, AnnotationUseSiteTarget::SetterParameter);
                    fir.setter = b.to_fir_property_accessor(
                        property.setter(t),
                        property,
                        property_type,
                        false,
                        setter_annotations,
                        setter_parameter_annotations,
                        is_companion_block_member,
                    );
                    if b.ctx.container_is_expect {
                        modifiers.set(Modifiers::EXPECT);
                    }
                    if is_static {
                        modifiers.set(Modifiers::STATIC);
                    }
                    b.d_mut(decl_id).kind = DeclKind::Property(fir.clone());
                    if property.has_delegate(t) {
                        let kt_delegate = property.delegate(t);
                        let delegate_expression = kt_delegate.and_then(|d| d.expression(t)).map(|e| e.0);
                        let wrapped_source = match (delegate_expression, kt_delegate) {
                            (Some(e), _) => b.fake(e, Desugaring::WrappedDelegate),
                            (None, Some(d)) => b.fake(d.0, Desugaring::WrappedDelegate),
                            _ => b.fake(property.0, Desugaring::WrappedDelegate),
                        };
                        let owner = has_owner_class && !is_static && b.current_dispatch_receiver_type().is_some();
                        let is_extension = property.receiver_type_reference(t).is_some() && !is_static;
                        let code = b.with_body(|b| {
                            let expression = b.to_fir_expression(delegate_expression, "Should have delegate", property.0);
                            b.build_wrapped_delegate(expression, wrapped_source, this_loc, owner, is_extension)
                        });
                        delegate = Some(code);
                        b.generate_accessors_by_delegate(&mut fir, code, this_loc, owner, is_extension, property_source);
                    }
                });
            }
            if is_local && delegate.is_some() {
                b.generate_accessors_by_delegate(&mut fir, delegate.unwrap(), this_loc, false, false, property_source);
            }
            fir.delegate = delegate;
            let annotations = if is_local {
                property_annotations
            } else {
                // `filterStandalonePropertyRelevantAnnotations(isVar)`
                property_annotations
                    .into_iter()
                    .filter(|a| {
                        let target = b.use_site_target_of(*a);
                        !matches!(
                            target,
                            Some(AnnotationUseSiteTarget::Field)
                                | Some(AnnotationUseSiteTarget::PropertyDelegateField)
                                | Some(AnnotationUseSiteTarget::PropertyGetter)
                        ) && (!is_var || !matches!(target, Some(AnnotationUseSiteTarget::SetterParameter) | Some(AnnotationUseSiteTarget::PropertySetter)))
                    })
                    .collect()
            };
            fir.context_parameters = b.add_context_parameters(property.context_parameter_lists(t)).into();
            b.set_decl(
                decl_id,
                Decl { source: property_source, name: property_name, origin: DeclOrigin::Source, modifiers, annotations: annotations.into(), kind: DeclKind::Property(fir) },
            );
        });
        decl_id
    }

    /// The `WrappedDelegate` expression with its `provideDelegate` call (the delegate part of
    /// `generateAccessorsByDelegate`).
    fn build_wrapped_delegate(&mut self, expression: ExprId, source: Source, property: DeclLoc, owner: bool, is_extension: bool) -> ExprId {
        let _ = is_extension;
        let delegate_call_source = source.with_kind(Desugaring::DelegatedPropertyDelegateExpression);
        let this_ref = self.delegate_this_ref(delegate_call_source, property, owner, false, true);
        let property_ref = self.delegate_property_ref(delegate_call_source, property);
        let arguments = vec![positional(delegate_call_source, this_ref), positional(delegate_call_source, property_ref)];
        let provide_delegate_call = self.call(
            delegate_call_source,
            Reference::Named { name: *names::PROVIDE_DELEGATE, source: delegate_call_source },
            Some(expression),
            arguments,
            CallOrigin::Operator,
        );
        self.expr(source, ExprKind::WrappedDelegate { expression, provide_delegate_call })
    }

    /// `thisRef` of `generateAccessorsByDelegate`.
    fn delegate_this_ref(&mut self, source: Source, property: DeclLoc, owner: bool, is_extension: bool, for_dispatch_receiver: bool) -> ExprId {
        if is_extension && !for_dispatch_receiver {
            let r = self.decl_ref(property);
            return self.expr(
                source,
                ExprKind::QualifiedAccess { callee: Reference::ImplicitThis(ImplicitThisTarget::ExtensionReceiver(r)), explicit_receiver: None, type_arguments: Vec::new().into(), resolved: None },
            );
        }
        if owner {
            if let Some(class) = self.current_dispatch_receiver_type() {
                return self.expr(
                    source,
                    ExprKind::QualifiedAccess { callee: Reference::ImplicitThis(ImplicitThisTarget::Class(class)), explicit_receiver: None, type_arguments: Vec::new().into(), resolved: None },
                );
            }
        }
        self.literal(Source::NONE, LiteralKind::Null, LiteralValue::Null)
    }

    /// `propertyRef` of `generateAccessorsByDelegate`.
    fn delegate_property_ref(&mut self, source: Source, property: DeclLoc) -> ExprId {
        let name = self.decl_name(property);
        let target = self.decl_ref(property);
        let type_parameters: Vec<DeclId> = match &self.arena_decl(property).kind {
            DeclKind::Property(p) => p.type_parameters.to_vec(),
            _ => Vec::new(),
        };
        let type_arguments = type_parameters
            .into_iter()
            .map(|tp| {
                let r = self.decl_ref(DeclLoc { key: property.key, id: tp });
                let tr = self.type_ref(source, TypeRefKind::TypeParameter(r));
                TypeProjectionRef::Invariant(tr, source)
            })
            .collect();
        self.expr(
            source,
            ExprKind::CallableReference {
                callee: Reference::Resolved { name, target, source },
                explicit_receiver: None,
                has_question_mark_at_lhs: false,
                type_arguments,
                error_arguments: None, resolved: None
            },
        )
    }

    /// `generateAccessorsByDelegate` (accessor part).
    fn generate_accessors_by_delegate(
        &mut self,
        fir: &mut PropertyDecl,
        delegate: Code,
        property: DeclLoc,
        owner: bool,
        is_extension: bool,
        explicit_declaration_source: Source,
    ) {
        let delegate_source = self.arena_ref(ArenaKey::Body(delegate.body)).exprs[delegate.root.idx()].source;
        let is_var = fir.is_var;
        let property_inline = self.d(property.id).modifiers.has(Modifiers::INLINE);
        let existing_getter = fir.getter.filter(|g| !matches!(&self.d(*g).kind, DeclKind::PropertyAccessor(a) if !a.is_default));
        if fir.getter.is_none() || existing_getter.is_some() {
            let (annotations, status, getter_source) = match existing_getter {
                Some(g) => {
                    let d = self.d(g);
                    let src = if d.source.is_real() { d.source } else { explicit_declaration_source.with_kind(Desugaring::DelegatedPropertyGetter) };
                    (d.annotations.clone(), d.modifiers, src)
                }
                None => (Default::default(), Modifiers(if property_inline { Modifiers::INLINE } else { 0 }), explicit_declaration_source.with_kind(Desugaring::DelegatedPropertyGetter)),
            };
            let id = existing_getter.unwrap_or_else(|| self.reserve_decl());
            let accessor_loc = self.loc(id);
            let body_fake_source = delegate_source.with_kind(Desugaring::DelegatedPropertyGetter);
            let body = self.with_body(|b| {
                let delegate_access = b.delegate_field_access(body_fake_source, property, owner);
                let this_ref = b.delegate_this_ref(body_fake_source, property, owner, is_extension, false);
                let property_ref = b.delegate_property_ref(body_fake_source, property);
                let call = b.call(
                    body_fake_source,
                    Reference::Named { name: *names::GET_VALUE, source: body_fake_source },
                    Some(delegate_access),
                    vec![positional(body_fake_source, this_ref), positional(body_fake_source, property_ref)],
                    CallOrigin::Operator,
                );
                let target = ReturnTarget::Function(b.decl_ref(accessor_loc));
                let ret = b.expr(body_fake_source, ExprKind::Return { target, result: call });
                b.single_expression_block(Fir::Expr(ret))
            });
            let return_type = self.implicit_type();
            let modifiers = Modifiers((status.0 & (VISIBILITY_BITS | Modifiers::INLINE | Modifiers::STATIC)) | Modifiers::FINAL);
            self.set_decl(
                id,
                Decl {
                    source: getter_source,
                    name: Name::new("<get>"),
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations,
                    kind: DeclKind::PropertyAccessor(AccessorDecl {
                        is_getter: true,
                        value_parameters: Vec::new().into(),
                        return_type,
                        body: Some(body),
                        has_expression_body: false,
                        is_default: false,
                        contract: None,
                    }),
                },
            );
            fir.getter = Some(id);
        }
        let existing_setter = fir.setter.filter(|s| !matches!(&self.d(*s).kind, DeclKind::PropertyAccessor(a) if !a.is_default));
        if is_var && (fir.setter.is_none() || existing_setter.is_some()) {
            let (annotations, status, setter_source, parameter_annotations) = match existing_setter {
                Some(s) => {
                    let d = self.d(s);
                    let src = if d.source.is_real() { d.source } else { explicit_declaration_source.with_kind(Desugaring::DelegatedPropertySetter) };
                    let param_annotations = match &d.kind {
                        DeclKind::PropertyAccessor(a) => a.value_parameters.first().map(|p| self.d(*p).annotations.clone()).unwrap_or_default(),
                        _ => Vec::new().into(),
                    };
                    (d.annotations.clone(), d.modifiers, src, param_annotations)
                }
                None => (
                    Default::default(),
                    Modifiers(if property_inline { Modifiers::INLINE } else { 0 }),
                    explicit_declaration_source.with_kind(Desugaring::DelegatedPropertySetter),
                    Default::default(),
                ),
            };
            let id = existing_setter.unwrap_or_else(|| self.reserve_decl());
            let accessor_loc = self.loc(id);
            let parameter_type = self.implicit_type();
            let parameter = self.decl(Decl {
                source: setter_source.with_kind(Desugaring::DelegatedPropertySetterValueParameter),
                name: *names::IMPLICIT_SET_PARAMETER,
                origin: DeclOrigin::Source,
                modifiers: Modifiers::default(),
                annotations: parameter_annotations,
                kind: DeclKind::ValueParameter(ValueParameterDecl {
                    type_ref: parameter_type,
                    default_value: None,
                    is_vararg: false,
                    is_crossinline: false,
                    is_noinline: false,
                    kind: ValueParameterKind::Regular,
                    val_or_var: None,
                }),
            });
            let parameter_loc = self.loc(parameter);
            let body_fake_source = delegate_source.with_kind(Desugaring::DelegatedPropertySetter);
            let body = self.with_body(|b| {
                let delegate_access = b.delegate_field_access(body_fake_source, property, owner);
                let this_ref = b.delegate_this_ref(body_fake_source, property, owner, is_extension, false);
                let property_ref = b.delegate_property_ref(body_fake_source, property);
                let value = b.generate_resolved_access_expression(body_fake_source, parameter_loc);
                let call = b.call(
                    body_fake_source,
                    Reference::Named { name: *names::SET_VALUE, source: body_fake_source },
                    Some(delegate_access),
                    vec![
                        positional(body_fake_source, this_ref),
                        positional(body_fake_source, property_ref),
                        positional(body_fake_source, value),
                    ],
                    CallOrigin::Operator,
                );
                let target = ReturnTarget::Function(b.decl_ref(accessor_loc));
                let ret = b.expr(body_fake_source, ExprKind::Return { target, result: call });
                b.single_expression_block(Fir::Expr(ret))
            });
            let return_type = self.implicit_unit_type();
            let modifiers = Modifiers((status.0 & (VISIBILITY_BITS | Modifiers::INLINE | Modifiers::STATIC)) | Modifiers::FINAL);
            self.set_decl(
                id,
                Decl {
                    source: setter_source,
                    name: Name::new("<set>"),
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations,
                    kind: DeclKind::PropertyAccessor(AccessorDecl {
                        is_getter: false,
                        value_parameters: vec![parameter].into(),
                        return_type,
                        body: Some(body),
                        has_expression_body: false,
                        is_default: false,
                        contract: None,
                    }),
                },
            );
            fir.setter = Some(id);
        }
    }

    /// `delegateAccess` of `generateAccessorsByDelegate`.
    fn delegate_field_access(&mut self, source: Source, property: DeclLoc, owner: bool) -> ExprId {
        let _ = owner;
        let r = self.decl_ref(property);
        self.expr(
            source,
            ExprKind::QualifiedAccess { callee: Reference::DelegateField { property: r, source }, explicit_receiver: None, type_arguments: Vec::new().into(), resolved: None },
        )
    }

    /// `KtPropertyAccessor?.toFirPropertyAccessor`.
    #[allow(clippy::too_many_arguments)]
    fn to_fir_property_accessor(
        &mut self,
        accessor: Option<KtPropertyAccessor>,
        property: KtProperty,
        property_type_ref: TypeRefId,
        is_getter: bool,
        accessor_annotations_from_property: Vec<ExprId>,
        parameter_annotations_from_property: Vec<ExprId>,
        is_companion_block_member: bool,
    ) -> Option<DeclId> {
        let t = self.t;
        let property_mods = self.mods(property);
        let accessor_mods = accessor.map(|a| self.mods(a)).unwrap_or_default();
        let mut modifiers = Modifiers::default();
        let visibility = if accessor_mods.0 & VISIBILITY_BITS != 0 { accessor_mods.0 & VISIBILITY_BITS } else { property_mods.0 & VISIBILITY_BITS };
        modifiers.0 |= visibility | (accessor_mods.0 & MODALITY_BITS);
        for bit in [Modifiers::INLINE, Modifiers::EXTERNAL, Modifiers::EXPECT] {
            if property_mods.has(bit) || accessor_mods.has(bit) {
                modifiers.set(bit);
            }
        }
        if property_mods.has(Modifiers::COMPANION) || is_companion_block_member {
            modifiers.set(Modifiers::STATIC);
        }
        let property_type_ref_to_use = self.copy_type_ref(self.type_loc(property_type_ref), Some(Desugaring::ImplicitTypeRef));
        match accessor {
            Some(accessor) if accessor.has_body(t) => {
                let source = self.src(accessor.0);
                let decl_id = self.reserve_decl();
                let return_type = if is_getter {
                    match accessor.type_reference(t) {
                        Some(r) => self.to_fir_type(r),
                        None => property_type_ref_to_use,
                    }
                } else {
                    self.to_fir_or_unit_type(accessor.type_reference(t))
                };
                let mut annotations = accessor_annotations_from_property;
                annotations.extend(self.extract_annotations(accessor));
                let target = FunctionTarget { label_name: None, is_lambda: false, is_anonymous: false, decl: self.loc(decl_id) };
                self.ctx.fir_function_targets.push(target);
                let params = accessor.value_parameters(t);
                let mut value_parameters: Vec<DeclId> = params
                    .into_iter()
                    .map(|p| self.to_fir_value_parameter(p, Some(property_type_ref_to_use), ValueParameterDeclaration::Setter, parameter_annotations_from_property.clone()))
                    .collect();
                if !is_getter && value_parameters.is_empty() {
                    let param_type = self.copy_type_ref(self.type_loc(property_type_ref_to_use), None);
                    value_parameters.push(self.decl(Decl {
                        source: source.with_kind(Desugaring::DefaultAccessorSetterValueParameter),
                        name: *names::DEFAULT_VALUE_PARAMETER,
                        origin: DeclOrigin::Source,
                        modifiers: Modifiers::default(),
                        annotations: parameter_annotations_from_property.into(),
                        kind: DeclKind::ValueParameter(ValueParameterDecl {
                            type_ref: param_type,
                            default_value: None,
                            is_vararg: false,
                            is_crossinline: false,
                            is_noinline: false,
                            kind: ValueParameterKind::Regular,
                            val_or_var: None,
                        }),
                    }));
                }
                let outer_contract = self.obtain_contract_description(accessor.contract_description(t));
                let (body, inner_contract) = self.with_forced_local_context(|b| b.build_fir_body(accessor.0));
                self.ctx.fir_function_targets.pop();
                self.set_decl(
                    decl_id,
                    Decl {
                        source,
                        name: Name::new(if is_getter { "<get>" } else { "<set>" }),
                        origin: DeclOrigin::Source,
                        modifiers,
                        annotations: annotations.into(),
                        kind: DeclKind::PropertyAccessor(AccessorDecl {
                            is_getter,
                            value_parameters: value_parameters.into(),
                            return_type,
                            body,
                            has_expression_body: !accessor.has_block_body(t),
                            is_default: false,
                            contract: outer_contract.or(inner_contract).map(Box::new),
                        }),
                    },
                );
                Some(decl_id)
            }
            _ if accessor.is_some() || is_getter || property.is_var(t) => {
                let property_source = match accessor {
                    Some(a) => self.src(a.0),
                    None => self.fake(property.0, if is_getter { Desugaring::DefaultAccessorGetter } else { Desugaring::DefaultAccessorSetter }),
                };
                let value_parameter = accessor.and_then(|a| a.value_parameters(t).into_iter().next());
                let mut annotations = match accessor {
                    Some(a) => self.extract_annotations(a),
                    None => Vec::new(),
                };
                annotations.extend(accessor_annotations_from_property);
                if is_getter {
                    Some(self.default_getter(property_source, property_type_ref_to_use, modifiers, annotations))
                } else {
                    let parameter_source = value_parameter.map(|p| self.src(p.0));
                    let setter = self.default_setter(
                        property_source,
                        property_type_ref_to_use,
                        parameter_source,
                        modifiers,
                        annotations,
                        parameter_annotations_from_property,
                    );
                    if let Some(type_reference) = value_parameter.and_then(|p| p.type_reference(t)) {
                        let type_ref = self.to_fir_type(type_reference);
                        if let DeclKind::PropertyAccessor(a) = &self.d(setter).kind {
                            if let Some(p) = a.value_parameters.first().copied() {
                                if let DeclKind::ValueParameter(vp) = &mut self.d_mut(p).kind {
                                    vp.type_ref = type_ref;
                                }
                            }
                        }
                    }
                    Some(setter)
                }
            }
            _ => None,
        }
    }

    /// `FirDefaultPropertyGetter`.
    pub(crate) fn default_getter(&mut self, source: Source, return_type: TypeRefId, modifiers: Modifiers, annotations: Vec<ExprId>) -> DeclId {
        self.decl(Decl {
            source,
            name: Name::new("<get>"),
            origin: DeclOrigin::Source,
            modifiers,
            annotations: annotations.into(),
            kind: DeclKind::PropertyAccessor(AccessorDecl {
                is_getter: true,
                value_parameters: Vec::new().into(),
                return_type,
                body: None,
                has_expression_body: false,
                is_default: true,
                contract: None,
            }),
        })
    }

    /// `FirDefaultPropertySetter`.
    pub(crate) fn default_setter(
        &mut self,
        source: Source,
        property_type: TypeRefId,
        parameter_source: Option<Source>,
        modifiers: Modifiers,
        annotations: Vec<ExprId>,
        parameter_annotations: Vec<ExprId>,
    ) -> DeclId {
        let parameter = self.decl(Decl {
            source: parameter_source.unwrap_or(source).with_kind(Desugaring::DefaultAccessorSetterValueParameter),
            name: *names::DEFAULT_VALUE_PARAMETER,
            origin: DeclOrigin::Source,
            modifiers: Modifiers::default(),
            annotations: parameter_annotations.into(),
            kind: DeclKind::ValueParameter(ValueParameterDecl {
                type_ref: property_type,
                default_value: None,
                is_vararg: false,
                is_crossinline: false,
                is_noinline: false,
                kind: ValueParameterKind::Regular,
                val_or_var: None,
            }),
        });
        // `FirImplicitUnitTypeRef(source)`
        let return_type = self.type_ref(source, TypeRefKind::ImplicitBuiltin(self.builtins.unit));
        self.decl(Decl {
            source,
            name: Name::new("<set>"),
            origin: DeclOrigin::Source,
            modifiers,
            annotations: annotations.into(),
            kind: DeclKind::PropertyAccessor(AccessorDecl {
                is_getter: false,
                value_parameters: vec![parameter].into(),
                return_type,
                body: None,
                has_expression_body: false,
                is_default: true,
                contract: None,
            }),
        })
    }

    /// `KtBackingField?.toFirBackingField`.
    fn to_fir_backing_field(
        &mut self,
        field: Option<KtBackingField>,
        property: KtProperty,
        property_return_type: TypeRefId,
        annotations_from_property: Vec<ExprId>,
        is_static: bool,
    ) -> DeclId {
        let t = self.t;
        let property_mods = self.mods(property);
        let field_mods = field.map(|f| self.mods(f)).unwrap_or_default();
        let mut modifiers = Modifiers(Modifiers::PRIVATE | (field_mods.0 & MODALITY_BITS) | (field_mods.0 & Modifiers::LATEINIT));
        for bit in [Modifiers::INLINE, Modifiers::EXTERNAL] {
            if property_mods.has(bit) || field_mods.has(bit) {
                modifiers.set(bit);
            }
        }
        if is_static {
            modifiers.set(Modifiers::STATIC);
        }
        let is_var = property.is_var(t);
        match field {
            Some(field) => {
                let initializer = self.to_initializer_expression(field.initializer(t), field.0);
                let type_ref = self.to_fir_or_implicit_type(field.type_reference(t));
                let source = self.src(field.0);
                let mut annotations = self.extract_annotations(field);
                annotations.extend(annotations_from_property);
                self.decl(Decl {
                    source,
                    name: *names::BACKING_FIELD,
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations: annotations.into(),
                    kind: DeclKind::BackingField { type_ref, initializer, is_var, is_default: false },
                })
            }
            None => {
                let source = self.fake(property.0, Desugaring::DefaultAccessorBackingField);
                let type_ref = self.copy_type_ref(self.type_loc(property_return_type), Some(Desugaring::DefaultAccessorBackingField));
                self.decl(Decl {
                    source,
                    name: *names::BACKING_FIELD,
                    origin: DeclOrigin::Source,
                    modifiers,
                    annotations: annotations_from_property.into(),
                    kind: DeclKind::BackingField { type_ref, initializer: None, is_var, is_default: true },
                })
            }
        }
    }
}

/// Lambda parameter type (`valueParameter.typeReference.toFirOrImplicitType()`).
fn b_type(b: &mut Builder<'_>, parameter: KtParameter) -> TypeRefId {
    let r = parameter.type_reference(b.t);
    b.to_fir_or_implicit_type(r)
}

/// `constructorDefaultVisibility` (as declared-modifier bits).
fn constructor_default_visibility(t: &ktrs_syntax::SyntaxTree, owner: KtClassOrObject) -> u64 {
    let kind: SyntaxKind = t.kind(owner.0);
    if kind == OBJECT_DECLARATION || owner.has_modifier(t, ENUM_KEYWORD) || kind == ENUM_ENTRY {
        Modifiers::PRIVATE
    } else if owner.has_modifier(t, SEALED_KEYWORD) {
        Modifiers::PROTECTED
    } else {
        0
    }
}

/// `shouldGenerateDelegatedSuperCall`.
fn should_generate_delegated_super_call(is_any_super_call: bool, is_expect_class: bool, is_enum_entry: bool, has_explicit_delegated_calls: bool) -> bool {
    if is_any_super_call {
        return false;
    }
    if is_expect_class {
        return !is_enum_entry && has_explicit_delegated_calls;
    }
    true
}

/// `AnnotationUseSiteTarget?.appliesToPrimaryConstructorParameter()` for non-null targets.
fn applies_to_primary_constructor_parameter(target: AnnotationUseSiteTarget) -> bool {
    matches!(
        target,
        AnnotationUseSiteTarget::ConstructorParameter | AnnotationUseSiteTarget::Receiver | AnnotationUseSiteTarget::File | AnnotationUseSiteTarget::All
    )
}

/// `isCallTheFirstStatementForPsi`.
fn is_call_the_first_statement(t: &ktrs_syntax::SyntaxTree, root: NodeId) -> bool {
    let mut stack: Vec<NodeId> = t.children(root).collect();
    stack.reverse();
    while let Some(child) = stack.pop() {
        match t.kind(child) {
            LBRACE | WHITE_SPACE | DOT | EOL_COMMENT | REFERENCE_EXPRESSION | ANNOTATION_ENTRY => {}
            CALL_EXPRESSION => return true,
            DOT_QUALIFIED_EXPRESSION | ANNOTATED_EXPRESSION => {
                let mut c: Vec<NodeId> = t.children(child).collect();
                c.reverse();
                stack.extend(c);
            }
            _ => return false,
        }
    }
    false
}

/// `firstFunctionCallInBlockHasLambdaArgumentWithLabelForPsi`.
fn function_call_has_label(t: &ktrs_syntax::SyntaxTree, root: NodeId) -> bool {
    let Some(call) = t.children(root).find(|c| t.kind(*c) == CALL_EXPRESSION) else { return false };
    let Some(lambda) = t.children(call).find(|c| t.kind(*c) == LAMBDA_ARGUMENT) else { return false };
    let mut children = t.children(lambda);
    match (children.next(), children.next()) {
        (Some(e), None) => t.kind(e) == LABELED_EXPRESSION,
        _ => false,
    }
}

/// `FirStatement.isContractBlockFirCheck()`.
fn is_contract_block_fir_check(arena: &Body, statement: ExprId) -> bool {
    let ExprKind::Call { callee, arguments, explicit_receiver, .. } = &arena.exprs[statement.idx()].kind else { return false };
    let Reference::Named { name, .. } = callee else { return false };
    if name.as_str() != "contract" {
        return false;
    }
    if arguments.len() != 1 || !matches!(arena.exprs[arguments[0].expr.idx()].kind, ExprKind::AnonymousFunction(_)) {
        return false;
    }
    let Some(receiver) = explicit_receiver else { return true };
    if !matches!(arena.exprs[receiver.idx()].kind, ExprKind::QualifiedAccess { .. } | ExprKind::Call { .. }) {
        return true;
    }
    let check_receiver = |e: ExprId, expected: &str| -> bool {
        let r = match &arena.exprs[e.idx()].kind {
            ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } => *explicit_receiver,
            _ => return false,
        };
        let Some(r) = r else { return false };
        match &arena.exprs[r.idx()].kind {
            ExprKind::QualifiedAccess { callee: Reference::Named { name, .. }, .. } => name.as_str() == expected,
            _ => false,
        }
    };
    if !check_receiver(statement, "contracts") {
        return false;
    }
    if !check_receiver(*receiver, "kotlin") {
        return false;
    }
    let receiver_of_receiver = match &arena.exprs[receiver.idx()].kind {
        ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } => *explicit_receiver,
        _ => None,
    };
    match receiver_of_receiver {
        Some(r) => match &arena.exprs[r.idx()].kind {
            ExprKind::QualifiedAccess { explicit_receiver, .. } | ExprKind::Call { explicit_receiver, .. } => explicit_receiver.is_none(),
            _ => false,
        },
        None => false,
    }
}

/// `KtLambdaExpression.isTrailingLambdaOnNewLine` (the light-tree variant of
/// `unexpectedTrailingLambdaOnNewLineOrNull`): the lambda (possibly labeled) is a
/// `LAMBDA_ARGUMENT` and the whitespace and comments right before that argument contain a line
/// break in a whitespace token.
fn is_trailing_lambda_on_new_line(t: &ktrs_syntax::SyntaxTree, lambda: ktrs_syntax::NodeId) -> bool {
    use ktrs_syntax::SyntaxKind as K;
    let Some(mut parent) = t.parent(lambda) else { return false };
    if t.kind(parent) == K::LABELED_EXPRESSION {
        let Some(p) = t.parent(parent) else { return false };
        parent = p;
    }
    if t.kind(parent) != K::LAMBDA_ARGUMENT {
        return false;
    }
    let Some(call) = t.parent(parent) else { return false };
    let siblings: Vec<ktrs_syntax::NodeId> = t.children(call).collect();
    let Some(index) = siblings.iter().position(|s| *s == parent) else { return false };
    siblings[..index]
        .iter()
        .rev()
        .take_while(|s| t.kind(**s).is_trivia())
        .any(|s| t.kind(*s) == K::WHITE_SPACE && t.node_text(*s).contains('\n'))
}
