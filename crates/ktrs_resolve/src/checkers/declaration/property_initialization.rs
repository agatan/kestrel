//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/{FirMemberPropertiesChecker,FirTopLevelPropertiesChecker}.kt (`checkProperty`,
//! `checkPropertyInitializer`, `reportMustBeInitialized`) from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust. The initialization graphs are analyzed while the bodies are
//! resolved (`crate::body::cfa`); this checker reads the recorded facts
//! ([`PropertyInitialization`]).
//!
//! Business concept: a property that stores a value must get one before its owner is used:
//! from its initializer, or by a definite assignment during the initialization of its class
//! (or file). Properties that cannot store a value (interfaces, abstract, extension, getter
//! only) must not have an initializer.
//!
//! Invariant: without recorded facts the initialization of the owner is unknown (bodies not
//! resolved, or not analyzable), and then no property is reported as uninitialized: a false
//! error is worse than a missed one.

use ktrs_sema::hir::{ClassKind, Code, DeclId, DeclKind, Modality, Modifiers, Source, TypeRefKind, Visibility};
use ktrs_sema::symbols::{status_flags as sf, CallableSymbol};
use ktrs_sema::types::{ErrorKind, TypeKind};

use crate::body::cfa::{DeadEnd, PropertyInitialization};
use crate::checkers::context::{Arena, CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::features::{self, supports};
use crate::checkers::symbol_renderer::callable_status;
use crate::dfa::host::DeclKey;

/// `FirMemberPropertiesChecker`.
pub fn member_properties_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let (DeclKind::Class(class) | DeclKind::AnonymousObject(class)) = &d.decl.kind else { return };
    let facts = ctx.bodies.property_initialization(Some(DeclKey { body: d.arena.body_id(), decl: d.id }));
    // `checkMemberPropertyInitialization`: the order of the declarations matters.
    let mut reached_dead_end = matches!(facts.as_ref().and_then(|f| f.dead_end), Some(DeadEnd::Enter));
    for &member in &class.declarations {
        if matches!(d.arena.decl(member).kind, DeclKind::Property(_)) {
            check_property(ctx, Some(d), d.arena, member, facts.as_ref(), !reached_dead_end, reporter);
        }
        if facts.as_ref().and_then(|f| f.dead_end) == Some(DeadEnd::After(member)) {
            reached_dead_end = true;
        }
    }
}

/// `FirTopLevelPropertiesChecker`.
pub fn top_level_properties_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let facts = ctx.bodies.property_initialization(None);
    for &declaration in &ctx.file.declarations {
        if matches!(ctx.file.decl(declaration).kind, DeclKind::Property(_)) {
            check_property(ctx, None, Arena::File(ctx.file), declaration, facts.as_ref(), true, reporter);
        }
    }
}

/// What the checks read from a property declaration.
struct Property<'a> {
    arena: Arena<'a>,
    decl: &'a ktrs_sema::hir::Decl,
    p: &'a ktrs_sema::hir::PropertyDecl,
    symbol: CallableSymbol,
    status: ktrs_sema::symbols::Status,
}

impl Property<'_> {
    fn accessor(&self, id: Option<DeclId>) -> Option<&ktrs_sema::hir::AccessorDecl> {
        match &self.arena.decl(id?).kind {
            DeclKind::PropertyAccessor(a) => Some(a),
            _ => None,
        }
    }
    /// `FirPropertyAccessorSymbol?.hasImplementation`.
    fn has_implementation(&self, id: Option<DeclId>) -> bool {
        self.accessor(id).is_some_and(|a| !a.is_default && a.body.is_some())
    }
    fn has_setter_accessor_implementation(&self) -> bool {
        self.has_implementation(self.p.setter)
    }
    fn has_any_accessor_implementation(&self) -> bool {
        self.has_implementation(self.p.getter) || self.has_setter_accessor_implementation()
    }
    fn has_all_accessor_implementation(&self) -> bool {
        self.has_implementation(self.p.getter) && (!self.p.is_var || self.has_setter_accessor_implementation())
    }
    /// The explicit backing field (`field = ...`), if any: (declaration, has an initializer).
    fn explicit_backing_field(&self) -> Option<(&ktrs_sema::hir::Decl, bool)> {
        let field = self.arena.decl(self.p.backing_field?);
        match &field.kind {
            DeclKind::BackingField { is_default: false, initializer, .. } => Some((field, initializer.is_some())),
            _ => None,
        }
    }
    fn is_abstract(&self) -> bool {
        self.status.modality == Modality::Abstract || self.decl.modifiers.has(Modifiers::ABSTRACT)
    }
    fn is_lateinit(&self) -> bool {
        self.decl.modifiers.has(Modifiers::LATEINIT)
    }
    /// `propertySymbol.isStatic` (members of companion blocks).
    fn is_static(&self) -> bool {
        self.decl.modifiers.has(Modifiers::STATIC)
    }
}

/// The source of the root expression of `code` (`initializerSource`, `delegate.source`).
fn code_source(ctx: &CheckerContext<'_>, arena: Arena<'_>, code: Code) -> Option<Source> {
    match arena {
        Arena::File(_) => ctx.bodies.resolved(code.body).map(|(resolved, root)| resolved.expr(root).source),
        Arena::Body(_, body) => Some(body.expr(code.root).source),
    }
}

/// `FirTypeRef.noExplicitType()`: the error type of a property without type, initializer,
/// delegate and typed getter (`ConeLocalVariableNoTypeOrInitializer`).
fn no_explicit_type(property: &Property<'_>) -> bool {
    if !matches!(property.arena.type_ref(property.p.return_type).kind, TypeRefKind::Implicit) {
        return false;
    }
    let Some(ty) = property.symbol.data().return_type.get() else { return false };
    match ty.kind() {
        TypeKind::Error { kind, .. } => matches!(&**kind, ErrorKind::Other(reason) if reason.starts_with("Cannot infer variable type without initializer") || &**reason == "getter without expression body"),
        _ => false,
    }
}

/// `checkProperty`.
fn check_property(ctx: &CheckerContext<'_>, containing: Option<&DeclNode<'_>>, arena: Arena<'_>, id: DeclId, facts: Option<&PropertyInitialization>, reachable: bool, reporter: &mut Reporter<'_>) {
    let decl = arena.decl(id);
    let DeclKind::Property(p) = &decl.kind else { return };
    // Properties without a declaration of their own (from constructor parameters) and the parts
    // of a destructuring declaration (`FirErrorProperty`) are not checked.
    if !decl.source.is_real() || p.is_destructuring_container || p.destructuring_container.is_some() {
        return;
    }
    let Some(Sym::Callable(symbol)) = ctx.symbol_of(arena, id) else { return };
    let property = Property { arena, decl, p, symbol, status: callable_status(ctx.r, symbol) };
    check_property_initializer(ctx, containing, &property, facts.map(|f| f.definitely_assigned.contains(&id)), reachable, reporter);

    let Some(containing) = containing else { return };
    let class_kind = match &containing.decl.kind {
        DeclKind::Class(c) | DeclKind::AnonymousObject(c) => c.class_kind,
        _ => return,
    };
    let is_interface = class_kind == ClassKind::Interface;
    let is_abstract = property.is_abstract();
    let visibility = crate::visibility::callable_visibility(ctx.r, symbol);
    let getter_is_default = property.accessor(p.getter).is_none_or(|g| g.is_default);
    if is_interface && matches!(visibility, Visibility::Private | Visibility::PrivateToThis) && !is_abstract && getter_is_default && !decl.modifiers.has(Modifiers::IN_COMPANION_BLOCK) {
        reporter.report(decl.source, "PRIVATE_PROPERTY_IN_INTERFACE", Vec::new());
    }
    if is_abstract {
        // `FirRegularClass.canHaveAbstractDeclaration`
        if let (DeclKind::Class(_), Some(class)) = (&containing.decl.kind, containing.class()) {
            let class_modality = ctx.r.modality(class);
            let can_have_abstract_declaration = is_interface || matches!(class_modality, Modality::Abstract | Modality::Sealed) || class_kind == ClassKind::EnumClass;
            if !can_have_abstract_declaration {
                reporter.report(
                    decl.source,
                    "ABSTRACT_PROPERTY_IN_NON_ABSTRACT_CLASS",
                    vec![crate::checkers::symbol_renderer::declaration_name(Sym::Callable(symbol)), crate::checkers::symbol_renderer::declaration_name(Sym::Class(class))],
                );
                return;
            }
        }
        if let Some(source) = p.initializer.and_then(|c| code_source(ctx, arena, c)) {
            reporter.report(source, "ABSTRACT_PROPERTY_WITH_INITIALIZER", Vec::new());
        }
        if let Some(source) = p.delegate.and_then(|c| code_source(ctx, arena, c)) {
            reporter.report(source, "ABSTRACT_DELEGATED_PROPERTY", Vec::new());
        }
    }
    // `shouldReportOpenInInterface`
    let inside_expect_class = is_inside_class_with(ctx, containing, sf::EXPECT);
    if decl.modifiers.has(Modifiers::OPEN) && is_interface && !decl.modifiers.has(Modifiers::ABSTRACT) && property.status.modality == Modality::Abstract && !inside_expect_class {
        reporter.report(decl.source, "REDUNDANT_OPEN_IN_INTERFACE", Vec::new());
    }
}

/// `isInsideSpecificClass`: the containing class or one of the classes around it has `flag`.
fn is_inside_class_with(ctx: &CheckerContext<'_>, containing: &DeclNode<'_>, flag: u32) -> bool {
    let has = |class: Option<ktrs_sema::symbols::ClassSymbol>| class.is_some_and(|c| ctx.r.class_status(c).has(flag));
    has(containing.class())
        || ctx.containing_declarations.iter().rev().any(|c| match (&c.decl.kind, c.symbol) {
            (DeclKind::Class(_), Some(Sym::Class(class))) => has(Some(class)),
            _ => false,
        })
}

/// `getEffectiveModality`: an `open` member of a final class is final.
fn effective_modality(ctx: &CheckerContext<'_>, property: &Property<'_>, containing: Option<&DeclNode<'_>>) -> Modality {
    let class_is_final = containing.and_then(|c| c.class()).is_some_and(|c| ctx.r.modality(c) == Modality::Final);
    if property.status.modality == Modality::Open && class_is_final {
        Modality::Final
    } else {
        property.status.modality
    }
}

/// `checkPropertyInitializer`. `is_definitely_assigned` is `None` when the initialization of
/// the owner is unknown.
fn check_property_initializer(ctx: &CheckerContext<'_>, containing: Option<&DeclNode<'_>>, property: &Property<'_>, is_definitely_assigned: Option<bool>, reachable: bool, reporter: &mut Reporter<'_>) {
    let (decl, p) = (property.decl, property.p);
    let is_interface = containing.is_some_and(|c| matches!(&c.decl.kind, DeclKind::Class(k) if k.class_kind == ClassKind::Interface));
    let in_interface_and_non_static = is_interface && !property.is_static();
    if property.is_abstract() {
        if p.initializer.is_none() && p.delegate.is_none() && no_explicit_type(property) {
            reporter.report(decl.source, "ABSTRACT_PROPERTY_WITHOUT_TYPE", Vec::new());
        }
        return;
    }
    let backing_field_required = crate::checkers::helpers::has_backing_field(ctx, property.arena, p, property.symbol, &property.status);
    if in_interface_and_non_static && backing_field_required && property.has_any_accessor_implementation() {
        reporter.report(decl.source, "BACKING_FIELD_IN_INTERFACE", Vec::new());
    }
    let is_expect = property.status.has(sf::EXPECT) || containing.is_some_and(|c| is_inside_class_with(ctx, c, sf::EXPECT));
    let explicit_backing_field = property.explicit_backing_field();

    if let Some(initializer) = p.initializer {
        let Some(source) = code_source(ctx, property.arena, initializer) else { return };
        if in_interface_and_non_static {
            reporter.report(source, "PROPERTY_INITIALIZER_IN_INTERFACE", Vec::new());
        } else if is_expect {
            reporter.report(source, "EXPECTED_PROPERTY_INITIALIZER", Vec::new());
        } else if !backing_field_required {
            reporter.report(source, "PROPERTY_INITIALIZER_NO_BACKING_FIELD", Vec::new());
        } else if p.receiver.is_some() && !super::companion_extension::is_companion_extension(property.decl) {
            reporter.report(source, "EXTENSION_PROPERTY_WITH_BACKING_FIELD", Vec::new());
        }
        return;
    }
    if let Some(delegate) = p.delegate {
        let Some(source) = code_source(ctx, property.arena, delegate) else { return };
        if in_interface_and_non_static {
            reporter.report(source, "DELEGATED_PROPERTY_IN_INTERFACE", Vec::new());
        } else if is_expect {
            reporter.report(source, "EXPECTED_DELEGATED_PROPERTY", Vec::new());
        }
        return;
    }

    // `isEffectivelyExternal`
    let accessor_is_external = |id: Option<DeclId>| id.is_some_and(|a| property.arena.decl(a).modifiers.has(Modifiers::EXTERNAL));
    let is_external = property.status.has(sf::EXTERNAL)
        || (accessor_is_external(p.getter) && (!p.is_var || accessor_is_external(p.setter)))
        || containing.is_some_and(|c| is_inside_class_with(ctx, c, sf::EXTERNAL));
    let getter = property.accessor(p.getter);
    let no_explicit_type = no_explicit_type(property) && explicit_backing_field.is_none() && getter.is_some_and(|g| g.is_default || g.body.is_some());
    let modality = effective_modality(ctx, property, containing);
    let is_private_in_class = containing.is_some() && matches!(crate::visibility::callable_visibility(ctx.r, property.symbol), Visibility::Private | Visibility::PrivateToThis);
    let assigned = is_definitely_assigned.unwrap_or(false);
    let is_correctly_initialized =
        explicit_backing_field.is_some_and(|(_, has_initializer)| has_initializer) || assigned && !property.has_setter_accessor_implementation() && (modality != Modality::Open || is_private_in_class);

    let mut initialization_error = false;
    let field_is_lateinit = explicit_backing_field.is_some_and(|(field, _)| field.modifiers.has(Modifiers::LATEINIT));
    if backing_field_required && !in_interface_and_non_static && !property.is_lateinit() && !field_is_lateinit && !is_expect && !is_external {
        if p.receiver.is_some() && !property.has_all_accessor_implementation() && explicit_backing_field.is_none() {
            reporter.report(decl.source, "EXTENSION_PROPERTY_MUST_HAVE_ACCESSORS_OR_BE_ABSTRACT", Vec::new());
            initialization_error = true;
        } else if !is_correctly_initialized && reachable {
            // Unknown initialization: nothing is reported (see the module documentation), and
            // the property is not reported for its missing type either, as upstream would not.
            initialization_error = true;
            if is_definitely_assigned.is_some() {
                let is_open_val_deferred_init_deprecation_warning = !supports(ctx.language(), features::ProhibitOpenValDeferredInitialization) && modality == Modality::Open && !p.is_var && assigned;
                let source = explicit_backing_field.map_or(decl.source, |(field, _)| field.source);
                report_must_be_initialized(ctx, containing, property, assigned, modality, source, is_open_val_deferred_init_deprecation_warning, reporter);
            }
        }
    }
    if !initialization_error && no_explicit_type {
        reporter.report(decl.source, if property.is_lateinit() { "LATEINIT_PROPERTY_WITHOUT_TYPE" } else { "PROPERTY_WITH_NO_TYPE_NO_INITIALIZER" }, Vec::new());
    }
    if property.is_lateinit() {
        if is_expect {
            reporter.report(decl.source, "EXPECTED_LATEINIT_PROPERTY", Vec::new());
        }
        if supports(ctx.language(), features::EnableDfaWarningsInK2)
            && backing_field_required
            && explicit_backing_field.is_none()
            && !in_interface_and_non_static
            && is_correctly_initialized
            && !has_transient_annotation(property)
        {
            reporter.report(decl.source, "UNNECESSARY_LATEINIT", Vec::new());
        }
    }
}

/// `@kotlin.jvm.Transient` on the backing field or `@kotlinx.serialization.Transient` on the
/// property: a `lateinit` that deserialization leaves uninitialized is not unnecessary.
fn has_transient_annotation(property: &Property<'_>) -> bool {
    let transient = [ktrs_sema::name::ClassId::from_string("kotlin/jvm/Transient"), ktrs_sema::name::ClassId::from_string("kotlinx/serialization/Transient")];
    let has = |symbol: CallableSymbol| symbol.data().annotations.get().is_some_and(|annotations| annotations.iter().any(|a| transient.contains(&a.class_id)));
    has(property.symbol) || property.symbol.data().accessors.get().and_then(|a| a.backing_field).is_some_and(has)
}

/// `reportMustBeInitialized`.
#[allow(clippy::too_many_arguments)]
fn report_must_be_initialized(
    ctx: &CheckerContext<'_>,
    containing: Option<&DeclNode<'_>>,
    property: &Property<'_>,
    is_definitely_assigned: bool,
    modality: Modality,
    source: Source,
    is_open_val_deferred_init_deprecation_warning: bool,
    reporter: &mut Reporter<'_>,
) {
    let suggest_making_it_final = containing.is_some() && !property.has_setter_accessor_implementation() && modality != Modality::Final && is_definitely_assigned;
    let suggest_making_it_abstract = containing.is_some() && !property.is_static() && !property.has_any_accessor_implementation() && property.explicit_backing_field().is_none();
    let has_primary_constructor = containing.is_some_and(|c| match &c.decl.kind {
        DeclKind::Class(k) | DeclKind::AnonymousObject(k) => k.declarations.iter().any(|m| matches!(&c.arena.decl(*m).kind, DeclKind::Constructor(k) if k.is_primary)),
        _ => false,
    });
    let is_missed_must_be_initialized_deprecation_warning =
        !supports(ctx.language(), features::ProhibitMissedMustBeInitializedWhenThereIsNoPrimaryConstructor) && containing.is_some() && !has_primary_constructor && is_definitely_assigned;
    let warning = is_missed_must_be_initialized_deprecation_warning || is_open_val_deferred_init_deprecation_warning;
    let factory = if property.explicit_backing_field().is_some() {
        "EXPLICIT_FIELD_MUST_BE_INITIALIZED"
    } else {
        match (suggest_making_it_final, suggest_making_it_abstract, warning) {
            (true, true, false) => "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT",
            (true, true, true) => "MUST_BE_INITIALIZED_OR_FINAL_OR_ABSTRACT_WARNING",
            (true, false, false) => "MUST_BE_INITIALIZED_OR_BE_FINAL",
            (true, false, true) => "MUST_BE_INITIALIZED_OR_BE_FINAL_WARNING",
            (false, true, false) => "MUST_BE_INITIALIZED_OR_BE_ABSTRACT",
            (false, true, true) => "MUST_BE_INITIALIZED_OR_BE_ABSTRACT_WARNING",
            (false, false, false) => "MUST_BE_INITIALIZED",
            (false, false, true) => "MUST_BE_INITIALIZED_WARNING",
        }
    };
    reporter.report(source, factory, Vec::new());
}
