//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/calls/Synthetics.kt
//! (`FirSyntheticPropertiesScope`), compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/
//! FirJavaSyntheticNamesProvider.kt and the accessor name conventions of core/compiler.common.jvm/
//! src/org/jetbrains/kotlin/load/java/{propertiesConventionUtil.kt, JvmAbi.kt} from the Kotlin
//! project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors,
//! Apache License 2.0). Modified: translated to Rust.
//!
//! A synthetic property is a `CallableKind::SyntheticProperty` symbol with
//! `Origin::Synthetic { kind: JavaSyntheticProperty }`, its getter (and setter) as accessors and
//! `original` = the getter. Symbols are cached per (session, getter, setter), so the same
//! accessors always yield the same property.
//!
//! Not ported: `isJavaTypeOnThePath`, unstable smart cast marking and
//! `originalForSubstitutionOverrideAttr`.

use std::cell::RefCell;
use std::sync::LazyLock;

use parking_lot::RwLock;
use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use ktrs_sema::hir::Modality;
use ktrs_sema::name::{CallableId, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{
    status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassSymbol, Origin, PropertyAccessors, SessionId, Signature, SyntheticKind,
};
use ktrs_sema::types::TypeId;
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};

use super::enhancement::signature::enhanced_member_info;
use super::session::{JavaLanguageFeature, JavaLanguageSettings};
use crate::member_scopes::{
    get_direct_overridden_members_with_base_scope, ContainingNamesAwareScope, FirScope, MemberWithBaseScope, NameSet, ScopeEnv, ScopeRef,
};

// ----------------------------------------------------------------------------- naming conventions

fn is_upper(c: char) -> bool {
    c.is_ascii_uppercase()
}

/// `decapitalizeSmartForCompiler(asciiOnly = true)`.
pub fn decapitalize_smart(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() || !is_upper(chars[0]) {
        return s.to_string();
    }
    if chars.len() == 1 || !is_upper(chars[1]) {
        let mut out = chars[0].to_ascii_lowercase().to_string();
        out.extend(&chars[1..]);
        return out;
    }
    let Some(first_lower) = chars.iter().position(|c| !is_upper(*c)) else {
        return s.to_ascii_lowercase();
    };
    let second_word_start = first_lower - 1;
    let mut out: String = chars[..second_word_start].iter().map(|c| c.to_ascii_lowercase()).collect();
    out.extend(&chars[second_word_start..]);
    out
}

/// `capitalizeAsciiOnly`.
fn capitalize_ascii(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// `capitalizeFirstWord(asciiOnly = true)`.
fn capitalize_first_word(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let Some(second_word_start) = (1..chars.len()).find(|i| !chars[*i].is_ascii_lowercase()) else {
        return s.to_ascii_uppercase();
    };
    let mut out: String = chars[..second_word_start].iter().map(|c| c.to_ascii_uppercase()).collect();
    out.extend(&chars[second_word_start..]);
    out
}

/// `JvmAbi.startsWithIsPrefix`.
pub fn starts_with_is_prefix(name: &str) -> bool {
    name.strip_prefix("is")
        .and_then(|r| r.chars().next())
        .is_some_and(|c| !c.is_ascii_lowercase())
}

/// `Name.isValidIdentifier`.
fn is_valid_identifier(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(|c| matches!(c, '.' | '/' | '\\' | '<' | '>' | ':' | ';' | '[' | ']'))
}

/// `propertyNameFromAccessorMethodName`.
fn property_name_from_accessor(method: Name, prefix: &str, remove_prefix: bool, add_prefix: Option<&str>) -> Option<Name> {
    if method.is_special() {
        return None;
    }
    let id = method.as_str();
    let rest = id.strip_prefix(prefix)?;
    if rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_lowercase()) {
        return None;
    }
    if let Some(add) = add_prefix {
        return Some(Name::new(&format!("{add}{rest}")));
    }
    if !remove_prefix {
        return Some(method);
    }
    let name = decapitalize_smart(rest);
    is_valid_identifier(&name).then(|| Name::new(&name))
}

/// `propertyNameByGetMethodName`.
pub fn property_name_by_get_method_name(method: Name) -> Option<Name> {
    property_name_from_accessor(method, "get", true, None).or_else(|| property_name_from_accessor(method, "is", false, None))
}

/// `propertyNamesBySetMethodName`.
pub fn property_names_by_set_method_name(method: Name) -> Vec<Name> {
    [
        property_name_from_accessor(method, "set", true, None),
        property_name_from_accessor(method, "set", true, Some("is")),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Accessor names derived from a name by the conventions below (at most three).
pub type AccessorNames = SmallVec<[Name; 3]>;

thread_local! {
    /// Per-thread memos of [`possible_get_method_names`] and
    /// [`property_names_candidates_by_accessor_name`]: pure functions of a name, asked for every
    /// property lookup through a Java class scope (string building and name interning otherwise).
    static GET_METHOD_NAMES: RefCell<FxHashMap<Name, AccessorNames>> = RefCell::default();
    static PROPERTY_NAME_CANDIDATES: RefCell<FxHashMap<Name, AccessorNames>> = RefCell::default();
}

fn memoized(memo: &'static std::thread::LocalKey<RefCell<FxHashMap<Name, AccessorNames>>>, name: Name, compute: fn(Name) -> AccessorNames) -> AccessorNames {
    if let Some(v) = memo.with_borrow(|m| m.get(&name).cloned()) {
        return v;
    }
    let v = compute(name);
    memo.with_borrow_mut(|m| m.insert(name, v.clone()));
    v
}

/// `possibleGetMethodNames`.
pub fn possible_get_method_names(property: Name) -> AccessorNames {
    memoized(&GET_METHOD_NAMES, property, compute_possible_get_method_names)
}

fn compute_possible_get_method_names(property: Name) -> AccessorNames {
    if property.is_special() {
        return AccessorNames::new();
    }
    let id = property.as_str();
    let Some(first) = id.chars().next() else { return AccessorNames::new() };
    if !(first.is_alphabetic() || first == '_' || first == '$') || first.is_ascii_uppercase() {
        return AccessorNames::new();
    }
    let mut result = AccessorNames::new();
    if starts_with_is_prefix(id) {
        result.push(property);
    }
    let c1 = capitalize_ascii(id);
    let c2 = capitalize_first_word(id);
    result.push(Name::new(&format!("get{c1}")));
    if c2 != c1 {
        result.push(Name::new(&format!("get{c2}")));
    }
    result.retain(|n| property_name_by_get_method_name(*n) == Some(property));
    result
}

/// `setMethodName(getMethodName)`.
pub fn set_method_name(getter: Name) -> Name {
    let id = getter.as_str();
    let rest = id
        .strip_prefix("get")
        .or_else(|| id.strip_prefix("is"))
        .unwrap_or_else(|| panic!("not a getter name: {id}"));
    Name::new(&format!("set{rest}"))
}

/// `getPropertyNamesCandidatesByAccessorName`.
pub fn property_names_candidates_by_accessor_name(name: Name) -> AccessorNames {
    memoized(&PROPERTY_NAME_CANDIDATES, name, compute_property_names_candidates_by_accessor_name)
}

fn compute_property_names_candidates_by_accessor_name(name: Name) -> AccessorNames {
    let s = name.as_str();
    if s.starts_with("get") || s.starts_with("is") {
        return property_name_by_get_method_name(name).into_iter().collect();
    }
    if s.starts_with("set") {
        return property_names_by_set_method_name(name).into_iter().collect();
    }
    super::jvm_signatures::property_name_candidates_by_special_getter_name(name).into_iter().collect()
}

// ----------------------------------------------------------------------------- symbols

type SyntheticKey = (SessionId, Name, CallableSymbol, Option<CallableSymbol>, Option<Modality>, bool);

static SYNTHETIC: LazyLock<RwLock<FxHashMap<SyntheticKey, CallableSymbol>>> = LazyLock::new(Default::default);
/// Synthetic properties whose getter overrides a JDK member hidden in its declaring class
/// (`FirSyntheticProperty.deprecatedOverrideOfHidden`).
static DEPRECATED_OVERRIDE_OF_HIDDEN: LazyLock<RwLock<FxHashSet<CallableSymbol>>> = LazyLock::new(Default::default);
/// The properties `FirSyntheticPropertiesScope` builds from a getter/setter pair
/// (`FirSimpleSyntheticPropertySymbol`), as opposed to `FirJavaOverriddenSyntheticPropertySymbol`.
static SIMPLE_SYNTHETIC: LazyLock<RwLock<FxHashSet<CallableSymbol>>> = LazyLock::new(Default::default);

/// `symbol is FirSyntheticPropertySymbol && symbol !is FirJavaOverriddenSyntheticPropertySymbol`.
pub fn is_simple_synthetic_property(symbol: CallableSymbol) -> bool {
    SIMPLE_SYNTHETIC.read().contains(&symbol)
}

/// `FirSimpleSyntheticPropertySymbol.deprecatedOverrideOfHidden`.
pub fn is_deprecated_override_of_hidden(p: CallableSymbol) -> bool {
    DEPRECATED_OVERRIDE_OF_HIDDEN.read().contains(&p)
}

fn build_synthetic_property(
    session: SessionId,
    id: CallableId,
    name: Name,
    getter: CallableSymbol,
    setter: Option<CallableSymbol>,
    modality: Option<Modality>,
    deprecated_override_of_hidden: bool,
) -> CallableSymbol {
    let key = (session, name, getter, setter, modality, deprecated_override_of_hidden);
    if let Some(s) = SYNTHETIC.read().get(&key) {
        return *s;
    }
    let g = getter.data();
    let mut data = CallableData::new(
        CallableKind::SyntheticProperty,
        id,
        Origin::Synthetic {
            session,
            kind: SyntheticKind::JavaSyntheticProperty,
        },
    );
    data.dispatch_class = g.dispatch_class;
    data.dispatch_receiver_type = g.dispatch_receiver_type;
    data.original = Some(getter);
    // `FirSyntheticProperty.typeParameters` are the getter's.
    data.type_parameters = g.type_parameters.clone();
    let s = CallableSymbol::alloc(data);
    let d = s.data();
    let mut status = *g.status.get().expect("getter status");
    status.flags &= sf::RETURN_VALUE_MUST_USE | sf::RETURN_VALUE_IGNORABLE;
    if setter.is_some() {
        status.flags |= sf::IS_VAR;
    }
    let gs = *g.status.get().expect("getter status");
    status.visibility = gs.visibility;
    status.modality = modality.unwrap_or(gs.modality);
    d.status.set(status).expect("fresh");
    // `FirSyntheticProperty.receiverParameter` / `contextParameters` are the getter's: an enhanced
    // Java getter that overrides an extension property has them (`getA(String $this)`).
    let accessor_shape = g.signature.get().map_or_else(Signature::default, |gs| Signature {
        receiver: gs.receiver,
        context_parameters: gs.context_parameters.clone(),
        value_parameters: Default::default(),
    });
    d.signature.set(accessor_shape).expect("fresh");
    // Unset while the getter's implicit type is not computed: `implicit::return_type` of the
    // property computes it through the getter.
    if let Some(t) = g.return_type.get() {
        d.return_type.set(*t).expect("fresh");
    }
    d.annotations.set(Box::new([])).expect("fresh");
    d.accessors
        .set(PropertyAccessors {
            getter: Some(getter),
            setter,
            backing_field: None,
        })
        .expect("fresh");
    d.constant.set(None).expect("fresh");
    let mut cache = SYNTHETIC.write();
    let s = *cache.entry(key).or_insert(s);
    if deprecated_override_of_hidden {
        DEPRECATED_OVERRIDE_OF_HIDDEN.write().insert(s);
    }
    s
}

/// `FirJavaOverriddenSyntheticPropertySymbol` built by `JavaClassUseSiteMemberScope` for a Kotlin
/// property implemented by Java accessors of `class`.
pub fn java_overridden_synthetic_property(class: ClassSymbol, name: Name, getter: CallableSymbol, setter: Option<CallableSymbol>, modality: Option<Modality>) -> CallableSymbol {
    let session = match class.data().origin {
        Origin::JavaSource { session } => session,
        // Library classes: the property belongs to no source session.
        _ => SessionId(u32::MAX),
    };
    build_synthetic_property(session, CallableId::member(class.class_id(), name), name, getter, setter, modality, false)
}

/// `FirSignatureEnhancement.enhance` of a `FirJavaOverriddenSyntheticPropertySymbol`: the same
/// property over its enhanced accessors.
pub fn java_overridden_synthetic_property_with_accessors(property: CallableSymbol, getter: CallableSymbol, setter: Option<CallableSymbol>) -> CallableSymbol {
    let d = property.data();
    let Origin::Synthetic { session, .. } = d.origin else { panic!("not a synthetic property: {:?}", d.id) };
    let modality = d.status.get().expect("synthetic property status").modality;
    build_synthetic_property(session, d.id, d.id.name, getter, setter, Some(modality), false)
}

/// The property of a Java annotation class method (`JavaAnnotationSyntheticPropertiesScope`):
/// the method's status with `final` modality.
pub fn java_annotation_synthetic_property(class: ClassSymbol, getter: CallableSymbol) -> CallableSymbol {
    let session = match class.data().origin {
        Origin::JavaSource { session } => session,
        _ => SessionId(u32::MAX),
    };
    let name = getter.name();
    build_synthetic_property(
        session,
        CallableId::member(class.class_id(), name),
        name,
        getter,
        None,
        Some(Modality::Final),
        false,
    )
}

/// The getter/setter of a synthetic property.
pub fn synthetic_property_accessors(p: CallableSymbol) -> Option<PropertyAccessors> {
    (p.kind() == CallableKind::SyntheticProperty).then(|| *p.data().accessors.get().expect("synthetic property accessors"))
}

// ----------------------------------------------------------------------------- scope

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum GetterCompatibility {
    Incompatible,
    HasKotlinOrigin,
    HasJavaOrigin,
}

/// `FirSyntheticPropertiesScope`.
pub struct SyntheticPropertiesScope {
    pub env: &'static dyn ScopeEnv,
    pub base_scope: ScopeRef,
    pub dispatch_receiver_type: TypeId,
    pub settings: JavaLanguageSettings,
    /// `isSuperCall`: the scope of a `super` receiver.
    pub is_super_call: bool,
    /// Computed on first use: most scopes are only asked for a few names.
    callable_names: std::sync::OnceLock<NameSet>,
    empty: NameSet,
}

impl SyntheticPropertiesScope {
    pub fn new(env: &'static dyn ScopeEnv, base_scope: ScopeRef, dispatch_receiver_type: TypeId, is_super_call: bool) -> SyntheticPropertiesScope {
        SyntheticPropertiesScope {
            env,
            base_scope,
            dispatch_receiver_type,
            settings: JavaLanguageSettings::new(env.language_version()),
            is_super_call,
            callable_names: std::sync::OnceLock::new(),
            empty: NameSet::default(),
        }
    }

    fn ctx(&self) -> TypeContext<'_> {
        TypeContext::new(self.env)
    }

    fn should_search_for_java_record_components(&self) -> bool {
        let Some(class) = self
            .dispatch_receiver_type
            .lower_bound_if_flexible()
            .class_id()
            .and_then(|c| self.env.class_symbol(c))
        else {
            return true;
        };
        super::facade::java_class_info(class).is_some_and(|i| i.java.is_record)
    }

    /// `isJavaRecordComponent` (fake overrides copy the attribute of their original).
    fn is_record_component(s: CallableSymbol) -> bool {
        let s = crate::member_scopes::unwrap_fake_overrides(s);
        let unenhanced = enhanced_member_info(s).map_or(s, |i| i.unenhanced);
        super::facade::java_member_info(unenhanced).is_some_and(|i| i.is_java_record_component)
    }

    fn check_get_and_create_synthetic(
        &self,
        property: Name,
        getter_name: Name,
        getter: CallableSymbol,
        need_setter: bool,
        processor: &mut dyn FnMut(CallableSymbol),
    ) {
        let g = getter.data();
        if !g.type_parameters.is_empty() || g.kind != CallableKind::Function {
            return;
        }
        let Some(sig) = g.signature.get() else { return };
        if !sig.value_parameters.is_empty() || sig.receiver.is_some() || !sig.context_parameters.is_empty() {
            return;
        }
        if g.status.get().is_some_and(|s| s.has(sf::STATIC)) {
            return;
        }
        let (compatibility, deprecated_override_of_hidden, original_java_getter) = self.getter_compatibility(getter);
        if compatibility == GetterCompatibility::Incompatible {
            return;
        }
        // `(getter.returnTypeRef as? FirResolvedTypeRef)?.coneType`: a Kotlin override with an
        // implicit return type (`override fun getText() = ""`) may not be resolved yet. It is
        // computed here when a setter is looked for (`tryCalculateReturnTypeOrNull`, error types
        // such as a recursion ignored); otherwise the property's type is computed with the
        // getter's on use (`implicit::return_type`).
        let mut getter_return_type = g.return_type.get().copied();
        if getter_return_type.is_none() && need_setter {
            getter_return_type = self.env.resolve_implicit_return_type(getter).filter(|t| !t.is_error());
        }
        // `void` getters (non-enhanced not-null `Unit`) make no property.
        let for_unit_check = original_java_getter.and_then(|o| o.data().return_type.get().copied()).or(getter_return_type);
        if for_unit_check.is_some_and(|t| {
            t.lower_bound_if_flexible().class_id() == Some(standard_class_ids().unit) && !ktrs_sema::typesystem::type_utils::has_enhanced_nullability(t)
        }) {
            return;
        }
        let mut matching_setter = None;
        if let (true, Some(getter_return_type)) = (need_setter, getter_return_type) {
            let setter_name = set_method_name(getter_name);
            self.base_scope.process_functions_by_name(setter_name, &mut |setter| {
                if matching_setter.is_some() {
                    return;
                }
                let sd = setter.data();
                if !sd.type_parameters.is_empty() || sd.status.get().is_some_and(|s| s.has(sf::STATIC)) {
                    return;
                }
                let Some(ss) = sd.signature.get() else { return };
                let [p] = &ss.value_parameters[..] else { return };
                if p.vararg_element.is_some() {
                    return;
                }
                if self.setter_type_is_consistent(property, getter, getter_return_type, setter, p.ty) {
                    matching_setter = Some(setter);
                }
            });
        }
        // `getter.symbol.originalOrSelf().dispatchReceiverClassLookupTagOrNull()`: the class of
        // the original getter, not of its substitution override (whose package can differ).
        let original = crate::member_scopes::original_or_self(getter);
        let class = original.data().dispatch_class.or_else(|| crate::member_scopes::containing_class_lookup_tag(original));
        let id = match class {
            Some(c) => CallableId::member(c, property),
            None => CallableId { name: property, ..g.id },
        };
        let symbol = build_synthetic_property(self.env.session_id(), id, property, getter, matching_setter, None, deprecated_override_of_hidden);
        if !SIMPLE_SYNTHETIC.read().contains(&symbol) {
            SIMPLE_SYNTHETIC.write().insert(symbol);
        }
        processor(symbol);
    }

    /// `setterTypeIsConsistentWithGetterType`: equal types, or a setter parameter that is a
    /// supertype of the getter's return type when an overridden synthetic property of a supertype
    /// has that setter (or the one it overrides) as its setter (`class Derived extends Base` that
    /// overrides only `getX()` with a narrower type).
    fn setter_type_is_consistent(&self, property: Name, getter: CallableSymbol, getter_return_type: TypeId, setter: CallableSymbol, setter_parameter_type: TypeId) -> bool {
        if AbstractTypeChecker::equal_types_ctx(self.ctx(), getter_return_type, setter_parameter_type, false, false) {
            return true;
        }
        if !AbstractTypeChecker::is_subtype_of_ctx(self.ctx(), getter_return_type, setter_parameter_type, false) {
            return false;
        }
        let process_overrides = |start: CallableSymbol, setter_to_compare: Option<CallableSymbol>| -> bool {
            let mut has_matching_setter = false;
            crate::member_scopes::process_direct_overridden_with_base_scope(self.base_scope, crate::member_scopes::OverriddenKind::Function, start, &mut |symbol, scope| {
                if has_matching_setter {
                    return crate::member_scopes::ProcessorAction::Stop;
                }
                // `symbol.dispatchReceiverType` (implicit as the `dispatch_class` of source members).
                let base_dispatch_receiver_type = symbol.data().dispatch_receiver_type.or_else(|| {
                    symbol.data().dispatch_class.and_then(|c| self.env.class_symbol(c)).map(super::facade::default_type)
                });
                let Some(base_dispatch_receiver_type) = base_dispatch_receiver_type else { return crate::member_scopes::ProcessorAction::Next };
                let synthetic_scope = SyntheticPropertiesScope::new(self.env, scope, base_dispatch_receiver_type, self.is_super_call);
                let target = setter_to_compare.unwrap_or(symbol);
                let mut found = false;
                synthetic_scope.process_properties_by_name(property, &mut |p| {
                    found |= p.data().accessors.get().is_some_and(|a| a.setter == Some(target));
                });
                if found {
                    has_matching_setter = true;
                    crate::member_scopes::ProcessorAction::Stop
                } else {
                    crate::member_scopes::ProcessorAction::Next
                }
            });
            has_matching_setter
        };
        process_overrides(setter, None) || process_overrides(getter, Some(setter))
    }

    /// `computeGetterCompatibility` (requires the base scope prewarmed for the getter's name):
    /// the compatibility, `deprecatedOverrideOfHidden` and the original Java getter.
    fn getter_compatibility(&self, getter: CallableSymbol) -> (GetterCompatibility, bool, Option<CallableSymbol>) {
        use super::mapped::{hidden_status_of_call, CallToPotentiallyHiddenSymbolResult as R};
        let kotlin_base_allowed = !self
            .settings
            .supports(JavaLanguageFeature::DontCreateSyntheticPropertiesWithoutBaseJavaGetter);
        let mut result = GetterCompatibility::Incompatible;
        let mut original_java_getter = None;
        let mut is_hidden_everywhere_beside_super_calls = false;
        let mut is_deprecated_override_of_hidden = false;
        let mut visited: FxHashSet<MemberWithBaseScope> = FxHashSet::default();
        let mut stack = vec![(getter, self.base_scope, false)];
        while let Some((symbol, scope, is_overridden)) = stack.pop() {
            match hidden_status_of_call(symbol, self.is_super_call, is_overridden) {
                R::Hidden => is_hidden_everywhere_beside_super_calls = true,
                R::VisibleWithDeprecation => is_deprecated_override_of_hidden = true,
                R::Visible => {}
            }
            let overridden = get_direct_overridden_members_with_base_scope(scope, symbol);
            // Members of mapped built-ins (`JvmMappedScope`) are copies of the JDK methods with
            // their (`Enhancement`) origin.
            let is_mapped_jdk_copy = symbol.data().origin.is_java() && symbol.data().original.is_some_and(|o| enhanced_member_info(o).is_some());
            if enhanced_member_info(symbol).is_some() || is_mapped_jdk_copy {
                let potential = if overridden.is_empty() {
                    original_java_getter = Some(symbol);
                    GetterCompatibility::HasJavaOrigin
                } else if kotlin_base_allowed {
                    GetterCompatibility::HasKotlinOrigin
                } else {
                    GetterCompatibility::Incompatible
                };
                result = result.max(potential);
            }
            for m in overridden {
                if visited.insert(m) {
                    stack.push((m.member, m.base_scope, true));
                }
            }
        }
        if is_hidden_everywhere_beside_super_calls {
            result = GetterCompatibility::Incompatible;
        }
        (result, is_deprecated_override_of_hidden, original_java_getter)
    }
}

impl FirScope for SyntheticPropertiesScope {
    fn process_properties_by_name(&self, name: Name, processor: &mut dyn FnMut(CallableSymbol)) {
        let mut getter_found = false;
        for getter_name in possible_get_method_names(name) {
            let mut getters = Vec::new();
            self.base_scope.process_functions_by_name(getter_name, &mut |g| getters.push(g));
            for g in getters {
                getter_found = true;
                self.check_get_and_create_synthetic(name, getter_name, g, true, processor);
            }
        }
        if !getter_found && self.should_search_for_java_record_components() {
            let mut candidates = Vec::new();
            self.base_scope.process_functions_by_name(name, &mut |g| candidates.push(g));
            for g in candidates {
                if Self::is_record_component(g) {
                    self.check_get_and_create_synthetic(name, name, g, false, processor);
                }
            }
        }
    }
}

impl ContainingNamesAwareScope for SyntheticPropertiesScope {
    fn callable_names(&self) -> &NameSet {
        self.callable_names.get_or_init(|| self.base_scope.callable_names().iter().flat_map(|n| property_names_candidates_by_accessor_name(*n)).collect())
    }
    fn classifier_names(&self) -> &NameSet {
        &self.empty
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let n = |s: &str| Name::new(s);
        assert_eq!(possible_get_method_names(n("name")).to_vec(), vec![n("getName"), n("getNAME")]);
        assert_eq!(
            possible_get_method_names(n("isEmpty")).to_vec(),
            vec![n("isEmpty"), n("getIsEmpty"), n("getISEmpty")]
        );
        assert_eq!(possible_get_method_names(n("url")).to_vec(), vec![n("getUrl"), n("getURL")]);
        assert_eq!(property_name_by_get_method_name(n("getURL")), Some(n("url")));
        assert_eq!(property_name_by_get_method_name(n("getURLConnection")), Some(n("urlConnection")));
        assert_eq!(property_name_by_get_method_name(n("getaX")), None);
        assert_eq!(property_names_by_set_method_name(n("setEmpty")), vec![n("empty"), n("isEmpty")]);
        assert_eq!(set_method_name(n("isEmpty")), n("setEmpty"));
    }
}
