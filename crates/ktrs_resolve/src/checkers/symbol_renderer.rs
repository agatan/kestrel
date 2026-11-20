//! Symbol renderers of diagnostic messages: `SYMBOL`, `SYMBOL_WITH_ALL_MODIFIERS`,
//! `SYMBOL_WITH_CONTAINING_DECLARATION`, `TYPE_PARAMETER_OWNER_SYMBOL` and the name renderers.
//!
//! Port of compiler/fir/diagnostic-renderers/src/org/jetbrains/kotlin/fir/analysis/diagnostics/
//! FirDiagnosticRenderers.kt (`symbolRenderer`) and the parts of compiler/fir/tree/src/org/
//! jetbrains/kotlin/fir/renderer/{FirRenderer,FirDeclarationRenderer,FirPartialModifierRenderer,
//! FirAllModifierRenderer,FirModifierRenderer,FirCallableSignatureRenderer,
//! FirCallableSignatureRendererForReadability,FirSupertypeRenderer}.kt that the diagnostic
//! configuration uses (no annotations, bodies, accessors, members or contracts), from the Kotlin
//! project 2.4.21 (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust, rendering symbols instead of
//! FIR declarations.

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{known, ClassId};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, SessionId, Status, ValueParam};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId, Variance};

use crate::session::Resolver;

use super::context::Sym;
use super::renderers::TypeRenderer;

/// Which modifiers a symbol renderer prints.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Modifiers {
    /// `FirPartialModifierRenderer(DiagnosticStaticPolicy)` (`SYMBOL`).
    Partial,
    /// `FirAllModifierRenderer(DiagnosticStaticPolicy)` (`SYMBOL_WITH_ALL_MODIFIERS`).
    All,
    /// None (`TYPE_PARAMETER_OWNER_SYMBOL`), which also renders no callable signature.
    None,
}

/// Renders symbols for one diagnostic.
pub struct SymbolRenderer<'r> {
    /// `None` for `TYPE_PARAMETER_OWNER_SYMBOL`, which needs no supertypes or statuses.
    r: Option<&'r Resolver>,
    session: SessionId,
    modifiers: Modifiers,
    types: TypeRenderer,
}

/// `FirDiagnosticRenderers.SYMBOL`.
pub fn symbol(r: &Resolver, session: SessionId, s: Sym) -> String {
    SymbolRenderer { r: Some(r), session, modifiers: Modifiers::Partial, types: TypeRenderer::short() }.render(s)
}

/// `FirDiagnosticRenderers.SYMBOL` of a callable.
pub fn callable(r: &Resolver, session: SessionId, c: CallableSymbol) -> String {
    symbol(r, session, Sym::Callable(c))
}

/// `FirDiagnosticRenderers.SYMBOL` of a class-like symbol.
pub fn class(r: &Resolver, session: SessionId, c: ClassSymbol) -> String {
    symbol(r, session, Sym::Class(c))
}

/// `FirDiagnosticRenderers.SYMBOL` of a value parameter of a signature (`name: Type`).
pub fn value_parameter(r: &Resolver, session: SessionId, p: &ValueParam) -> String {
    let mut out = String::new();
    SymbolRenderer { r: Some(r), session, modifiers: Modifiers::Partial, types: TypeRenderer::short() }.value_parameter(p, &mut out);
    out
}

/// `FirDiagnosticRenderers.SYMBOL_WITH_ALL_MODIFIERS`.
pub fn symbol_with_all_modifiers(r: &Resolver, session: SessionId, s: Sym) -> String {
    SymbolRenderer { r: Some(r), session, modifiers: Modifiers::All, types: TypeRenderer::short() }.render(s)
}

/// `FirDiagnosticRenderers.TYPE_PARAMETER_OWNER_SYMBOL`: the owner with its type parameters
/// and their bounds, without modifiers, signature or supertypes (`class B<X : A<X>>`,
/// `fun <T, S : T> test`).
pub fn type_parameter_owner(s: Sym) -> String {
    SymbolRenderer { r: None, session: SessionId(0), modifiers: Modifiers::None, types: TypeRenderer::short() }.render(s)
}

/// `FirDiagnosticRenderers.SYMBOL_WITH_CONTAINING_DECLARATION`: `'fun f(): Unit' defined in
/// 'a.B'` for members, the quoted symbol otherwise.
pub fn symbol_with_containing_declaration(r: &Resolver, session: SessionId, s: Sym) -> String {
    let containing = match s {
        Sym::Callable(c) => c.data().id.class,
        Sym::TypeParameter(t) => match t.data().owner.get() {
            Some(ktrs_sema::symbols::TypeParamOwner::Class(c) | ktrs_sema::symbols::TypeParamOwner::TypeAlias(c)) => Some(c.class_id()),
            _ => None,
        },
        Sym::Class(_) => None,
    };
    let rendered = symbol(r, session, s);
    match containing {
        Some(id) => format!("'{rendered}' defined in {}", name_of_declaration_or_file(Some(id))),
        None => format!("'{rendered}'"),
    }
}

/// `FirDiagnosticRenderers.NAME_OF_DECLARATION_OR_FILE`.
pub fn name_of_declaration_or_file(id: Option<ClassId>) -> String {
    match id {
        Some(id) => format!("'{}'", id.as_fq_name().as_string()),
        None => "file".to_string(),
    }
}

/// `FirDiagnosticRenderers.DECLARATION_NAME`.
pub fn declaration_name(s: Sym) -> String {
    match s {
        Sym::Callable(c) => c.name().as_str().to_string(),
        Sym::Class(c) => c.class_id().short_name().as_str().to_string(),
        Sym::TypeParameter(t) => t.name().as_str().to_string(),
    }
}

/// `FirDiagnosticRenderers.RENDER_CLASS_OR_OBJECT_QUOTED`.
pub fn class_or_object_quoted(c: ClassSymbol) -> String {
    let kind = match c.data().like {
        ClassLikeKind::Class(ClassKind::Object) => "Object",
        ClassLikeKind::Class(ClassKind::Interface) => "Interface",
        _ => "Class",
    };
    format!("{kind} '{}'", c.class_id().relative().as_string())
}

/// `FirDiagnosticRenderers.RENDER_CLASS_OR_OBJECT_NAME_QUOTED`: the kind word of
/// `RENDER_CLASS_OR_OBJECT` and the short name.
pub fn class_or_object_name_quoted(c: ClassSymbol) -> String {
    let is_companion = c.data().status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::COMPANION));
    let prefix = match c.data().like {
        ClassLikeKind::Class(_) if is_companion => "companion object",
        ClassLikeKind::Class(ClassKind::Interface) => "interface",
        ClassLikeKind::Class(ClassKind::EnumClass) => "enum class",
        ClassLikeKind::Class(ClassKind::EnumEntry) => "enum entry",
        ClassLikeKind::Class(_) if c.class_id().is_local() => "object",
        ClassLikeKind::Class(_) => "class",
        ClassLikeKind::AnonymousObject => "object",
        ClassLikeKind::TypeAlias => "typealias",
    };
    format!("{prefix} '{}'", c.class_id().short_name().as_str())
}

impl SymbolRenderer<'_> {
    fn r(&self) -> &Resolver {
        self.r.expect("symbol rendering with modifiers needs the resolver")
    }

    fn status(&self, c: CallableSymbol) -> Status {
        match c.data().status.get() {
            Some(st) => *st,
            None => callable_status(self.r(), c),
        }
    }

    fn render(&self, s: Sym) -> String {
        let mut out = String::new();
        match s {
            Sym::Class(c) => self.class(c, &mut out),
            Sym::Callable(c) => self.callable(c, &mut out),
            Sym::TypeParameter(t) => out.push_str(t.name().as_str()),
        }
        out.trim().to_string()
    }

    fn modifier(out: &mut String, m: &str) {
        out.push_str(m);
        out.push(' ');
    }

    /// `FirModifierRenderer.Visibility.asString`.
    fn visibility(v: Visibility) -> &'static str {
        match v {
            Visibility::Public => "public",
            Visibility::Protected => "protected",
            Visibility::Internal => "internal",
            Visibility::Private => "private",
            Visibility::PrivateToThis => "private/*private to this*/",
            Visibility::Local => "local",
            Visibility::PackagePrivate => "public/*package*/",
            Visibility::ProtectedAndPackage => "protected/*protected and package*/",
            Visibility::Unknown => "public?",
        }
    }

    fn modality(m: Modality) -> &'static str {
        match m {
            Modality::Final => "final",
            Modality::Sealed => "sealed",
            Modality::Open => "open",
            Modality::Abstract => "abstract",
        }
    }

    /// `renderModifiers(memberDeclaration)` of the partial or all-modifier renderer.
    /// `static_modifier` is `DiagnosticStaticPolicy.renderStatic`.
    fn member_modifiers(&self, st: Status, is_local_property: bool, is_java_interface: bool, static_modifier: Option<&str>, is_value_class: bool, out: &mut String) {
        let all = self.modifiers == Modifiers::All;
        if all && !is_local_property {
            Self::modifier(out, Self::visibility(st.visibility));
            Self::modifier(out, Self::modality(st.modality));
        }
        if st.has(sf::EXPECT) {
            Self::modifier(out, "expect");
        }
        if st.has(sf::ACTUAL) {
            Self::modifier(out, "actual");
        }
        if all && st.has(sf::EXTERNAL) {
            Self::modifier(out, "external");
        }
        if all && st.has(sf::OVERRIDE) {
            Self::modifier(out, "override");
        }
        if st.has(sf::STATIC) {
            if let Some(m) = static_modifier {
                Self::modifier(out, m);
            }
        }
        if st.has(sf::INNER) {
            Self::modifier(out, "inner");
        }
        if st.has(sf::COMPANION) {
            Self::modifier(out, "companion");
        }
        if st.has(sf::DATA) {
            Self::modifier(out, "data");
        }
        if st.has(sf::FUN_INTERFACE) && !is_java_interface {
            Self::modifier(out, "fun");
        }
        if all {
            if st.has(sf::INLINE) {
                Self::modifier(out, "inline");
            }
            if is_value_class {
                Self::modifier(out, "value");
            }
            if st.has(sf::OPERATOR) {
                Self::modifier(out, "operator");
            }
            if st.has(sf::INFIX) {
                Self::modifier(out, "infix");
            }
            if st.has(sf::TAILREC) {
                Self::modifier(out, "tailrec");
            }
        }
        if st.has(sf::SUSPEND) {
            Self::modifier(out, "suspend");
        }
        if all {
            if st.has(sf::CONST) {
                Self::modifier(out, "const");
            }
            if st.has(sf::LATEINIT) {
                Self::modifier(out, "lateinit");
            }
        }
    }

    /// `FirRenderer.visitRegularClass` / `visitTypeAlias` / `visitAnonymousObject`.
    fn class(&self, c: ClassSymbol, out: &mut String) {
        let d = c.data();
        if d.like == ClassLikeKind::AnonymousObject {
            out.push_str("object : ");
            self.separated_types(self.r().supertypes(c), out);
            return;
        }
        if self.modifiers != Modifiers::None {
            let st = self.r().class_status(c);
            let is_java_interface = d.like == ClassLikeKind::Class(ClassKind::Interface) && d.origin.is_java();
            let is_value = st.has(sf::VALUE_CLASS);
            self.member_modifiers(st, false, is_java_interface, static_policy(d.origin, false), is_value, out);
        }
        out.push_str(match d.like {
            ClassLikeKind::TypeAlias => "typealias",
            ClassLikeKind::Class(ClassKind::Class) => "class",
            ClassLikeKind::Class(ClassKind::Interface) => "interface",
            ClassLikeKind::Class(ClassKind::EnumClass) => "enum class",
            ClassLikeKind::Class(ClassKind::EnumEntry) => "enum entry",
            ClassLikeKind::Class(ClassKind::AnnotationClass) => "annotation class",
            ClassLikeKind::Class(ClassKind::Object) => "object",
            ClassLikeKind::AnonymousObject => unreachable!(),
        });
        out.push(' ');
        out.push_str(d.class_id.short_name().as_str());
        // `renderTypeParameters`: a `FirOuterClassTypeParameterRef` is `Outer(name)`.
        if !d.type_parameters.is_empty() {
            out.push('<');
            for (i, p) in d.type_parameters.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                self.type_parameter_ref(*p, d.like != ClassLikeKind::TypeAlias && !crate::session::is_own_type_parameter(*p, c), out);
            }
            out.push('>');
        }
        if self.modifiers == Modifiers::None {
            return;
        }
        if d.like == ClassLikeKind::TypeAlias {
            if let Some(expanded) = d.alias_expansion.get() {
                out.push_str(" = ");
                out.push_str(&self.types.render_type_ref(*expanded));
            }
            return;
        }
        let supertypes = self.r().supertypes(c);
        if !supertypes.is_empty() {
            out.push_str(" : ");
            self.separated_types(supertypes, out);
        }
    }

    fn separated_types(&self, types: &[TypeId], out: &mut String) {
        for (i, t) in types.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            out.push_str(&self.types.render_type_ref(*t));
        }
    }

    /// `renderTypeParameters` of type parameter references.
    fn type_parameters(&self, params: &[TypeParamId], out: &mut String) {
        if params.is_empty() {
            return;
        }
        out.push('<');
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.type_parameter(*p, out);
        }
        out.push('>');
    }

    /// `FirRenderer.renderTypeParameter`: bounds other than a nullable `Any` are rendered.
    fn type_parameter(&self, p: TypeParamId, out: &mut String) {
        self.type_parameter_ref(p, false, out);
    }

    /// `renderTypeParameter(typeParameter, forOuterTypeRef)`.
    fn type_parameter_ref(&self, p: TypeParamId, for_outer_type_ref: bool, out: &mut String) {
        let d = p.data();
        // `modifierRenderer?.renderModifiers(typeParameter)`: no modifier renderer, no `reified`.
        if d.is_reified && !matches!(self.modifiers, Modifiers::None) {
            out.push_str("reified ");
        }
        match d.variance {
            Variance::Invariant => {}
            Variance::In => out.push_str("in "),
            Variance::Out => out.push_str("out "),
        }
        if for_outer_type_ref {
            out.push_str("Outer(");
            out.push_str(d.name.as_str());
            out.push(')');
        } else {
            out.push_str(d.name.as_str());
        }
        // `meaningfulBounds`: a flexible `Any!` is not a lookup-tag-based type, so it is kept.
        let bounds: Vec<TypeId> = d.bounds.get().map(|b| b.iter().copied().filter(|b| !(b.is_marked_nullable() && is_any_class(*b))).collect()).unwrap_or_default();
        if !bounds.is_empty() {
            out.push_str(" : ");
            self.separated_types(&bounds, out);
        }
    }

    /// `FirRenderer.visitCallableDeclaration` (and `visitConstructor`, `visitValueParameter`,
    /// `visitPropertyAccessor`).
    fn callable(&self, c: CallableSymbol, out: &mut String) {
        let d = c.data();
        let sig = d.signature.get();
        match d.kind {
            CallableKind::ValueParameter => {
                // `visitValueParameter`; the symbol does not record vararg/default flags.
                out.push_str(d.id.name.as_str());
                out.push_str(": ");
                if let Some(t) = d.return_type.get() {
                    out.push_str(&self.types.render_type_ref(*t));
                }
                return;
            }
            CallableKind::Constructor => {
                self.contexts(sig.map(|s| &s.context_parameters[..]).unwrap_or(&[]), out);
                if self.modifiers == Modifiers::All {
                    Self::modifier(out, Self::visibility(self.status(c).visibility));
                }
                if self.modifiers != Modifiers::None {
                    let st = self.status(c);
                    if st.has(sf::EXPECT) {
                        Self::modifier(out, "expect");
                    }
                    if st.has(sf::ACTUAL) {
                        Self::modifier(out, "actual");
                    }
                }
                // `dispatchReceiverType` of inner class constructors.
                if let Some(outer) = self.inner_constructor_outer(c) {
                    out.push_str(&self.types.render(outer));
                    out.push('.');
                }
                out.push_str("constructor");
                let params = crate::calls::symbol_utils::type_parameters(c, |id| self.r().class_like(self.session, id));
                self.type_parameters(params, out);
                if self.modifiers != Modifiers::None {
                    self.value_parameters(sig.map(|s| &s.value_parameters[..]).unwrap_or(&[]), out);
                } else {
                    out.push_str("()");
                }
                out.push_str(": ");
                if let Some(t) = d.return_type.get() {
                    out.push_str(&self.types.render_type_ref(*t));
                }
                return;
            }
            CallableKind::PropertyAccessor => {
                let is_getter = d.id.name.as_str().starts_with("<get-");
                out.push_str(if is_getter { "get" } else { "set" });
                self.value_parameters(sig.map(|s| &s.value_parameters[..]).unwrap_or(&[]), out);
                out.push_str(": ");
                if let Some(t) = d.return_type.get() {
                    out.push_str(&self.types.render_type_ref(*t));
                }
                return;
            }
            _ => {}
        }
        self.contexts(sig.map(|s| &s.context_parameters[..]).unwrap_or(&[]), out);
        // `visitMemberDeclaration`.
        // `FirProperty.isLocal`: a variable of a body, not a member property of a local class.
        let is_local = matches!(d.kind, CallableKind::LocalVariable) || matches!(d.origin, Origin::Local { .. }) && d.kind == CallableKind::Property && d.dispatch_class.is_none();
        if self.modifiers != Modifiers::None && !matches!(d.kind, CallableKind::LocalVariable) {
            let st = self.status(c);
            let static_modifier = static_policy(d.origin, d.kind == CallableKind::EnumEntry);
            self.member_modifiers(st, is_local, false, static_modifier, false, out);
        }
        let keyword = match d.kind {
            CallableKind::Function => "fun".to_string(),
            CallableKind::AnonymousFunction => "fun".to_string(),
            CallableKind::Property | CallableKind::LocalVariable | CallableKind::SyntheticProperty => {
                let prefix = if is_local { "local " } else { "" };
                format!("{prefix}{}", if is_var(c, self.status(c)) { "var" } else { "val" })
            }
            CallableKind::Field => "field".to_string(),
            CallableKind::EnumEntry => "enum entry".to_string(),
            _ => "unknown".to_string(),
        };
        out.push_str(&keyword);
        if !d.type_parameters.is_empty() {
            out.push(' ');
            self.type_parameters(&d.type_parameters, out);
        }
        out.push(' ');
        if let Some(receiver) = sig.and_then(|s| s.receiver) {
            out.push_str(&self.types.render_type_ref(receiver));
            out.push('.');
        }
        out.push_str(d.id.name.as_str());
        if matches!(d.kind, CallableKind::Function | CallableKind::AnonymousFunction) && self.modifiers != Modifiers::None {
            self.value_parameters(sig.map(|s| &s.value_parameters[..]).unwrap_or(&[]), out);
        }
        if self.modifiers == Modifiers::None {
            return;
        }
        out.push_str(": ");
        if let Some(t) = d.return_type.get() {
            out.push_str(&self.types.render_type_ref(*t));
        }
    }

    /// The outer class type of an inner class constructor (`dispatchReceiverType`).
    fn inner_constructor_outer(&self, c: CallableSymbol) -> Option<TypeId> {
        // Type alias constructors have no dispatch receiver type (their outer type is a receiver
        // parameter, which constructors do not render).
        if matches!(c.data().origin, Origin::Synthetic { kind: ktrs_sema::symbols::SyntheticKind::TypeAliasConstructor, .. }) {
            return None;
        }
        let class = c.data().dispatch_class.and_then(|id| self.r().class_like(self.session, id))?;
        if !self.r().class_status(class).has(sf::INNER) {
            return None;
        }
        let outer = class.class_id().outer().and_then(|id| self.r().class_like(self.session, id))?;
        Some(crate::member_scopes::default_type(outer))
    }

    fn contexts(&self, params: &[ValueParam], out: &mut String) {
        if params.is_empty() {
            return;
        }
        out.push_str("context(");
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.value_parameter(p, out);
        }
        out.push_str(") ");
    }

    fn value_parameters(&self, params: &[ValueParam], out: &mut String) {
        out.push('(');
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.value_parameter(p, out);
        }
        out.push(')');
    }

    /// `FirCallableSignatureRenderer.renderParameter` (for readability: vararg element types,
    /// ` = ...` defaults, `_` for unused names).
    fn value_parameter(&self, p: &ValueParam, out: &mut String) {
        if p.is_crossinline {
            out.push_str("crossinline ");
        }
        if p.is_noinline {
            out.push_str("noinline ");
        }
        if p.vararg_element.is_some() {
            out.push_str("vararg ");
        }
        if p.name != known::NO_NAME_PROVIDED {
            if p.name == known::UNDERSCORE_FOR_UNUSED_VAR {
                out.push('_');
            } else {
                out.push_str(p.name.as_str());
            }
            out.push_str(": ");
        }
        match p.vararg_element {
            Some(element) => out.push_str(&self.types.render(element)),
            None => out.push_str(&self.types.render_type_ref(p.ty)),
        }
        if p.has_default {
            out.push_str(" = ...");
        }
    }
}

/// The resolved status of a callable, or before STATUS (header-phase diagnostics) the declared
/// one of its source declaration (copies: of their original).
pub fn callable_status(r: &Resolver, c: CallableSymbol) -> Status {
    if let Some(st) = c.data().status.get() {
        return *st;
    }
    match (c.data().origin, c.data().original) {
        (Origin::Source { file, decl, .. }, _) => {
            let (session, idx) = r.file_loc(file);
            crate::session::provisional_callable_status(r.session(session).file(idx), decl)
        }
        (_, Some(original)) => callable_status(r, original),
        (origin, None) => panic!("status of {:?} ({origin:?}) is not resolved", c.data().id),
    }
}

/// `DiagnosticStaticPolicy.renderStatic`.
fn static_policy(origin: Origin, is_enum_entry: bool) -> Option<&'static str> {
    if is_enum_entry {
        None
    } else if origin.is_java() {
        Some("static")
    } else {
        Some("companion")
    }
}

fn is_var(c: CallableSymbol, status: Status) -> bool {
    let d = c.data();
    match d.kind {
        CallableKind::SyntheticProperty => d.accessors.get().is_some_and(|a| a.setter.is_some()),
        _ => status.has(sf::IS_VAR),
    }
}

fn is_any_class(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, .. } if *class == ktrs_sema::standard::standard_class_ids().any)
}
