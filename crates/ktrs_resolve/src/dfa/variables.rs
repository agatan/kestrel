//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/DfaVariables.kt and
//! core/compiler.common/src/org/jetbrains/kotlin/types/SmartcastStability.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! `RealVariable` is an `Arc` with a precomputed hash; equality ignores `originalType` like
//! upstream (captured types differ between accesses of the same stable variable).

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use ktrs_sema::types::{TypeId, TypeKind};

use super::flow::Flow;
use super::host::{DfaHost, DfaSymbol, ExprRef, ExprShape, VariableDeclInfo};

/// `SmartcastStability`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SmartcastStability {
    StableValue,
    ExpectProperty,
    PropertyWithGetter,
    AlienPublicProperty,
    CapturedVariable,
    MutableProperty,
    DelegatedProperty,
}

impl SmartcastStability {
    /// `str`.
    pub fn as_str(self) -> &'static str {
        match self {
            SmartcastStability::StableValue => "stable val",
            SmartcastStability::ExpectProperty => "expect property",
            SmartcastStability::PropertyWithGetter => "custom getter",
            SmartcastStability::AlienPublicProperty => "alien public",
            SmartcastStability::CapturedVariable => "captured var",
            SmartcastStability::MutableProperty => "member",
            SmartcastStability::DelegatedProperty => "delegate",
        }
    }
    /// `description`.
    pub fn description(self) -> &'static str {
        match self {
            SmartcastStability::PropertyWithGetter => "property that has an open or custom getter",
            SmartcastStability::AlienPublicProperty => "public API property declared in different module",
            SmartcastStability::CapturedVariable => "local variable that is mutated in a capturing closure",
            SmartcastStability::MutableProperty => "mutable property that could be mutated concurrently",
            SmartcastStability::DelegatedProperty => "delegated property",
            s => s.as_str(),
        }
    }
}

struct RealVariableData {
    symbol: DfaSymbol,
    is_implicit: bool,
    dispatch_receiver: Option<RealVariable>,
    extension_receiver: Option<RealVariable>,
    original_type: TypeId,
    hash: u64,
}

/// `RealVariable`.
#[derive(Clone)]
pub struct RealVariable(Arc<RealVariableData>);

impl RealVariable {
    pub fn new(
        symbol: DfaSymbol,
        is_implicit: bool,
        dispatch_receiver: Option<RealVariable>,
        extension_receiver: Option<RealVariable>,
        original_type: TypeId,
    ) -> RealVariable {
        let mut h = rustc_hash::FxHasher::default();
        symbol.hash(&mut h);
        is_implicit.hash(&mut h);
        dispatch_receiver.as_ref().map(|r| r.0.hash).hash(&mut h);
        extension_receiver.as_ref().map(|r| r.0.hash).hash(&mut h);
        let hash = h.finish();
        RealVariable(Arc::new(RealVariableData { symbol, is_implicit, dispatch_receiver, extension_receiver, original_type, hash }))
    }

    /// `RealVariable.implicit`.
    pub fn implicit(symbol: DfaSymbol, ty: TypeId) -> RealVariable {
        RealVariable::new(symbol, true, None, None, ty)
    }

    #[inline]
    pub fn symbol(&self) -> DfaSymbol {
        self.0.symbol
    }
    #[inline]
    pub fn is_implicit(&self) -> bool {
        self.0.is_implicit
    }
    #[inline]
    pub fn dispatch_receiver(&self) -> Option<&RealVariable> {
        self.0.dispatch_receiver.as_ref()
    }
    #[inline]
    pub fn extension_receiver(&self) -> Option<&RealVariable> {
        self.0.extension_receiver.as_ref()
    }
    #[inline]
    pub fn original_type(&self) -> TypeId {
        self.0.original_type
    }

    /// `mapReceivers`.
    pub fn map_receivers(&self, mut f: impl FnMut(&RealVariable) -> RealVariable) -> RealVariable {
        let d = self.dispatch_receiver().map(&mut f);
        let e = self.extension_receiver().map(&mut f);
        RealVariable::new(self.symbol(), self.is_implicit(), d, e, self.original_type())
    }

    /// `getStability(flow, session)`.
    pub fn get_stability<H: DfaHost + ?Sized>(&self, flow: &Flow, host: &H) -> SmartcastStability {
        if !self.is_implicit() {
            let decl = host.variable_decl_info(self.symbol());
            let stability = property_stability(decl);
            let features = host.features();
            if features.unstable_smartcast_on_delegated_properties {
                if let VariableDeclInfo::Property(p) = decl {
                    if p.is_delegated {
                        return SmartcastStability::DelegatedProperty;
                    }
                }
            }
            if let Some(s) = stability.inherent_instability() {
                return s;
            }
            if stability.check_receiver() && self.dispatch_receiver().is_some_and(|r| !r.has_final_type(flow, host)) {
                return SmartcastStability::PropertyWithGetter;
            }
            if stability.check_module()
                && !host.is_in_current_or_friend_module(self.symbol())
                && !(features.allow_smart_casts_on_value_class_underlying_properties && host.is_value_class_underlying_property(self.symbol()))
            {
                return SmartcastStability::AlienPublicProperty;
            }
            // Members of unstable values should always be unstable, as the receiver could've changed.
            if let Some(r) = self.dispatch_receiver() {
                let s = r.get_stability(flow, host);
                if s != SmartcastStability::StableValue {
                    return s;
                }
            }
            // No need to check extension receiver, as properties with one cannot be stable by symbol stability.
        }
        SmartcastStability::StableValue
    }

    fn has_final_type<H: DfaHost + ?Sized>(&self, flow: &Flow, host: &H) -> bool {
        is_final(self.original_type(), host)
            || flow.get_type_statement(&DataFlowVariable::Real(self.clone())).is_some_and(|s| s.upper_types.iter().any(|t| is_final(*t, host)))
    }
}

impl PartialEq for RealVariable {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.hash == other.0.hash
                && self.0.symbol == other.0.symbol
                && self.0.is_implicit == other.0.is_implicit
                && self.0.dispatch_receiver == other.0.dispatch_receiver
                && self.0.extension_receiver == other.0.extension_receiver)
    }
}
impl Eq for RealVariable {}

impl Hash for RealVariable {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.0.hash);
    }
}

impl fmt::Debug for RealVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_implicit() {
            f.write_str(if matches!(self.symbol(), DfaSymbol::Callable(_)) { "context@" } else { "this@" })?;
        }
        match self.symbol() {
            DfaSymbol::Class(c) => write!(f, "{}", c.class_id())?,
            DfaSymbol::Callable(c) | DfaSymbol::ExtensionReceiver(c) => write!(f, "{}", render_callable_id(c))?,
        }
        match (self.dispatch_receiver(), self.extension_receiver()) {
            (Some(d), Some(e)) => write!(f, "({:?}, {:?})", d, e),
            (Some(r), None) | (None, Some(r)) => write!(f, "({:?})", r),
            (None, None) => Ok(()),
        }
    }
}

/// `CallableId.toString()` (`<local>/name` for local callables).
pub fn render_callable_id(c: ktrs_sema::symbols::CallableSymbol) -> String {
    let d = c.data();
    if matches!(d.origin, ktrs_sema::symbols::Origin::Local { .. }) {
        return format!("<local>/{}", d.id.name);
    }
    let pkg = d.id.package.as_string().replace('.', "/");
    match d.id.class {
        Some(cls) => format!("{}/{}.{}", pkg, cls.relative().as_string(), d.id.name),
        None => format!("{}/{}", pkg, d.id.name),
    }
}

/// `PropertyStability`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PropertyStability {
    PrivateOrConstVal,
    PublicFinalVal,
    PublicOpenVal,
    CapturedVariable,
    ExpectProperty,
    PropertyWithGetter,
    MutableProperty,
    DelegatedProperty,
}

impl PropertyStability {
    fn inherent_instability(self) -> Option<SmartcastStability> {
        match self {
            PropertyStability::PrivateOrConstVal | PropertyStability::PublicFinalVal | PropertyStability::PublicOpenVal => None,
            PropertyStability::CapturedVariable => Some(SmartcastStability::CapturedVariable),
            PropertyStability::ExpectProperty => Some(SmartcastStability::ExpectProperty),
            PropertyStability::PropertyWithGetter => Some(SmartcastStability::PropertyWithGetter),
            PropertyStability::MutableProperty => Some(SmartcastStability::MutableProperty),
            PropertyStability::DelegatedProperty => Some(SmartcastStability::DelegatedProperty),
        }
    }
    fn check_module(self) -> bool {
        matches!(self, PropertyStability::PublicFinalVal | PropertyStability::PublicOpenVal)
    }
    fn check_receiver(self) -> bool {
        self == PropertyStability::PublicOpenVal
    }
}

fn property_stability(decl: VariableDeclInfo) -> PropertyStability {
    match decl {
        VariableDeclInfo::NotAVariable | VariableDeclInfo::EnumEntry | VariableDeclInfo::ErrorProperty | VariableDeclInfo::ValueParameter => {
            PropertyStability::PrivateOrConstVal
        }
        VariableDeclInfo::BackingField { is_val } => {
            if is_val {
                PropertyStability::PrivateOrConstVal
            } else {
                PropertyStability::MutableProperty
            }
        }
        VariableDeclInfo::Field { is_val } => {
            if is_val {
                PropertyStability::PublicFinalVal
            } else {
                PropertyStability::MutableProperty
            }
        }
        VariableDeclInfo::Property(p) => {
            if p.is_expect {
                PropertyStability::ExpectProperty
            } else if p.is_delegated {
                PropertyStability::DelegatedProperty
            } else if p.is_local {
                // Local vars are only *sometimes* unstable (when there are concurrent assignments).
                if !p.is_var {
                    PropertyStability::PrivateOrConstVal
                } else {
                    PropertyStability::CapturedVariable
                }
            } else if p.is_var || p.is_lateinit {
                PropertyStability::MutableProperty
            } else if p.is_instance_extension || p.has_custom_getter {
                PropertyStability::PropertyWithGetter
            } else if p.is_private {
                PropertyStability::PrivateOrConstVal
            } else if p.is_final {
                PropertyStability::PublicFinalVal
            } else {
                PropertyStability::PublicOpenVal
            }
        }
    }
}

/// `ConeKotlinType.isFinal(session)`.
fn is_final<H: DfaHost + ?Sized>(t: TypeId, host: &H) -> bool {
    let ctx = host.type_context();
    match t.kind() {
        TypeKind::Flexible { lower, .. } | TypeKind::Dynamic { lower, .. } => is_final(*lower, host),
        TypeKind::DefinitelyNotNull { original } => is_final(*original, host),
        TypeKind::Class { .. } => {
            let expanded = ctx.fully_expanded_type(t);
            expanded
                .class_id()
                .and_then(|c| ctx.env.class_info(c))
                .is_some_and(|info| info.modality() == ktrs_sema::hir::Modality::Final)
        }
        TypeKind::TypeParameter { param, .. } => ctx.env.type_parameter_bounds(*param).iter().any(|b| is_final(*b, host)),
        TypeKind::Intersection { types, .. } => types.iter().any(|x| is_final(*x, host)),
        TypeKind::Captured { constructor, .. } => constructor.data().supertypes.get().is_some_and(|s| s.iter().any(|x| is_final(*x, host))),
        TypeKind::IntegerLiteral { .. } => true,
        // Error types are class-like types without a symbol upstream.
        TypeKind::Error { .. } => false,
        TypeKind::Stub { .. } | TypeKind::TypeVariable { .. } => false,
    }
}

/// `DataFlowVariable`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum DataFlowVariable {
    Real(RealVariable),
    /// `SyntheticVariable(fir)`.
    Synthetic(ExprRef),
}

impl fmt::Debug for DataFlowVariable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DataFlowVariable::Real(r) => r.fmt(f),
            DataFlowVariable::Synthetic(e) => write!(f, "#{}", e.0),
        }
    }
}

impl DataFlowVariable {
    #[inline]
    pub fn as_real(&self) -> Option<&RealVariable> {
        match self {
            DataFlowVariable::Real(r) => Some(r),
            DataFlowVariable::Synthetic(_) => None,
        }
    }
    #[inline]
    pub fn is_real(&self) -> bool {
        matches!(self, DataFlowVariable::Real(_))
    }
    #[inline]
    pub fn is_synthetic(&self) -> bool {
        matches!(self, DataFlowVariable::Synthetic(_))
    }

    /// `originalType`.
    pub fn original_type<H: DfaHost + ?Sized>(&self, host: &H) -> TypeId {
        match self {
            DataFlowVariable::Real(r) => r.original_type(),
            DataFlowVariable::Synthetic(e) => host.type_of(*e),
        }
    }

    /// `DataFlowVariable.of(fir, unwrap, unwrapInReceivers)`.
    ///
    /// `unwrap(variable, in_receivers)` is `unwrap` for the variable of `fir` itself and
    /// `unwrapInReceivers` (`in_receivers == true`) for the variables of its receivers; returning
    /// `None` aborts the whole operation.
    pub fn of<H: DfaHost + ?Sized>(
        host: &H,
        fir: ExprRef,
        unwrap: &mut dyn FnMut(RealVariable, bool) -> Option<RealVariable>,
    ) -> Option<DataFlowVariable> {
        of_inner(host, fir, false, unwrap)
    }
}

fn of_inner<H: DfaHost + ?Sized>(
    host: &H,
    fir: ExprRef,
    in_receivers: bool,
    unwrap: &mut dyn FnMut(RealVariable, bool) -> Option<RealVariable>,
) -> Option<DataFlowVariable> {
    let unwrapped = unwrap_element(host, fir)?;
    let shape = host.shape(unwrapped);
    let (symbol, is_implicit, receivers) = match shape {
        ExprShape::ThisReceiver { bound } => (bound, true, None),
        ExprShape::ResolvedQualifier { class, .. } => (class.map(DfaSymbol::Class), false, None),
        ExprShape::Resolvable { callee, dispatch_receiver, extension_receiver, .. } => {
            let is_implicit = callee.is_some_and(|c| c.is_context_parameter);
            let symbol = callee.filter(|c| is_implicit || matches!(c.symbol, DfaSymbol::Class(_)) || c.is_variable).map(|c| c.symbol);
            (symbol, is_implicit, Some((dispatch_receiver, extension_receiver)))
        }
        _ => (None, false, None),
    };
    let Some(symbol) = symbol else {
        return Some(DataFlowVariable::Synthetic(unwrapped));
    };
    let (dispatch, extension) = receivers.unwrap_or((None, None));
    let mut receiver_vars = [None, None];
    for (i, r) in [dispatch, extension].into_iter().enumerate() {
        let Some(r) = r else { continue };
        match of_inner(host, r, true, unwrap) {
            None => return None,
            Some(DataFlowVariable::Real(v)) => receiver_vars[i] = Some(v),
            Some(DataFlowVariable::Synthetic(_)) => return Some(DataFlowVariable::Synthetic(unwrapped)),
        }
    }
    let [dispatch_var, extension_var] = receiver_vars;
    let original_type = host.type_of(unwrapped);
    let v = RealVariable::new(symbol, is_implicit, dispatch_var, extension_var, original_type);
    unwrap(v, in_receivers).map(DataFlowVariable::Real)
}

/// `FirExpression.unwrapElement()`.
pub fn unwrap_element<H: DfaHost + ?Sized>(host: &H, mut e: ExprRef) -> Option<ExprRef> {
    loop {
        e = match host.shape(e) {
            ExprShape::SmartCast { original } => original,
            ExprShape::SafeCall { selector, .. } => selector?,
            ExprShape::CheckedSafeCallSubject { original_receiver } => original_receiver,
            ExprShape::CheckNotNull { argument } => argument,
            ExprShape::DesugaredAssignmentValueReference { expression } => expression,
            _ => return Some(e),
        }
    }
}

/// `unwrapSmartcastExpression()`.
pub fn unwrap_smartcast_expression<H: DfaHost + ?Sized>(host: &H, mut e: ExprRef) -> ExprRef {
    while let ExprShape::SmartCast { original } = host.shape(e) {
        e = original;
    }
    e
}
