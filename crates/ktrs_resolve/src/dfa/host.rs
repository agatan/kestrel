//! The boundary between data flow analysis and body resolution.
//!
//! Upstream, `FirDataFlowAnalyzer` reads everything it needs directly from FIR elements
//! (`fir.resolvedType`, `calleeReference.symbol`, `dispatchReceiver`, `symbol.fir.isVar`, ...)
//! and from `BodyResolveTransformerComponents` (implicit receiver stack, visibility checker,
//! return type calculator, equals contract calculator, sealed/enum siblings). In ktrs resolved
//! expressions are owned by body resolution, so this module defines:
//!
//! - [`ExprRef`]: identity of an expression (what `SyntheticVariable(fir)` and CFG nodes hold).
//!   Allocated by body resolution; it must be unique for the lifetime of one
//!   `DataFlowAnalyzerContext` and stable across smart-cast rewrapping, exactly like FIR object
//!   identity.
//! - [`DeclKey`]: identity of a declaration in the HIR of the file being resolved.
//! - [`DfaSymbol`]: the symbol a `RealVariable` is bound to.
//! - [`DfaHost`]: the narrow set of queries/callbacks the analyzer makes.
//!
//! Every query corresponds to one upstream FIR access, named in its doc comment.

use ktrs_sema::hir::{BodyId, DeclId, ExprId, FileId, HirFile};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol};
use ktrs_sema::typesystem::TypeContext;
use ktrs_sema::types::{TypeId, TypeParamId};

use super::contracts::ResolvedContract;

/// Identity of an expression (FIR object identity).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ExprRef(pub u32);

/// Identity of a declaration in the HIR of the current file: `body == None` for the file arena.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DeclKey {
    pub body: Option<BodyId>,
    pub decl: DeclId,
}

/// `FirBasedSymbol` of a `RealVariable`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DfaSymbol {
    /// Variables (properties, locals, parameters, fields, enum entries), functions.
    Callable(CallableSymbol),
    /// Classes and objects (`this@C`, object accesses, static receivers).
    Class(ClassSymbol),
    /// `FirReceiverParameterSymbol` of the extension receiver of a callable or lambda.
    ExtensionReceiver(CallableSymbol),
}

/// `FirSafeCallKind`.
pub use ktrs_sema::hir::SafeCallKind;

/// Literal value of a `FirLiteralExpression` as far as DFA is concerned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiteralConst {
    Null,
    Bool(bool),
    Other,
}

/// The callee of a `FirResolvable`, after `unwrapFakeOverridesIfNecessary`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Callee {
    pub symbol: DfaSymbol,
    /// `symbol is FirVariableSymbol && symbol !is FirSyntheticPropertySymbol`.
    pub is_variable: bool,
    /// `symbol.isContextParameter()`.
    pub is_context_parameter: bool,
    /// `symbol is FirEnumEntrySymbol || symbol is FirRegularClassSymbol && classKind.isObject`
    /// (`processEqContractsForExhaustiveness.isSingleton`).
    pub is_singleton: bool,
}

/// The structural facts DFA reads from an expression (`unwrapElement`, `DataFlowVariable.of`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExprShape {
    /// `FirSmartCastExpression`.
    SmartCast { original: ExprRef },
    /// `FirSafeCallExpression`; `selector` is `None` for non-expression selectors (`a?.x = b`).
    SafeCall { receiver: ExprRef, selector: Option<ExprRef>, kind: SafeCallKind },
    /// `FirCheckedSafeCallSubject`.
    CheckedSafeCallSubject { original_receiver: ExprRef },
    /// `FirCheckNotNullCall`.
    CheckNotNull { argument: ExprRef },
    /// `FirDesugaredAssignmentValueReferenceExpression`.
    DesugaredAssignmentValueReference { expression: ExprRef },
    /// `FirThisReceiverExpression` with its bound symbol.
    ThisReceiver { bound: Option<DfaSymbol> },
    /// `FirResolvedQualifier`: `qualifierSymbol?.fullyExpandedClass()` and
    /// `accessedObjectSymbol` (when it is a singleton, see `Callee::is_singleton`).
    ResolvedQualifier { class: Option<ClassSymbol>, singleton_object: Option<DfaSymbol> },
    /// `FirCallableReferenceAccess`.
    CallableReference,
    /// Any other `FirResolvable` (property access, function call, ...).
    Resolvable {
        callee: Option<Callee>,
        dispatch_receiver: Option<ExprRef>,
        extension_receiver: Option<ExprRef>,
        /// `FirPropertyAccessExpression` (used by `processEqContractsForExhaustiveness`).
        is_property_access: bool,
    },
    /// `FirLiteralExpression`.
    Literal(LiteralConst),
    /// `FirWhenSubjectExpression` (`whenSubject` is the subject expression); a property access
    /// of the subject variable (`variable`, `None` without subject variable).
    WhenSubject { subject: Option<ExprRef>, variable: Option<Callee> },
    /// `FirAnonymousFunctionExpression`.
    AnonymousFunction(DeclKey),
    Other,
}

/// What `RealVariable.propertyStability` reads from `symbol.fir`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum VariableDeclInfo {
    /// `symbol.fir !is FirVariable` (classes, objects, functions).
    NotAVariable,
    EnumEntry,
    ErrorProperty,
    ValueParameter,
    BackingField { is_val: bool },
    /// `FirField` (Java fields, delegate fields).
    Field { is_val: bool },
    Property(PropertyInfo),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct PropertyInfo {
    pub is_expect: bool,
    /// `delegate != null`.
    pub is_delegated: bool,
    /// `FirProperty.isDelegated` (`origin == Delegated`): a member implemented by class
    /// delegation (`class C(d: I) : I by d`).
    pub is_delegated_member: bool,
    /// `symbol is FirLocalPropertySymbol`.
    pub is_local: bool,
    pub is_var: bool,
    pub is_lateinit: bool,
    /// `isInstanceExtension` (has an extension receiver).
    pub is_instance_extension: bool,
    /// `getter !is FirDefaultPropertyAccessor?` (custom getter).
    pub has_custom_getter: bool,
    pub is_private: bool,
    pub is_final: bool,
    /// `isEffectivelyLocal` (local, or in a local class? upstream: local property symbols).
    pub is_effectively_local: bool,
    /// `isImplicitWhenSubjectVariable`.
    pub is_implicit_when_subject: bool,
}

/// `InlineStatus` of an anonymous function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InlineStatus {
    Inline,
    CrossInline,
    NoInline,
    Unknown,
}

/// The facts the analyzer needs about a function call for `processConditionalContract`.
pub struct CallContractInfo {
    /// `callee.symbol.callableId == StandardClassIds.Callables.not`: the dispatch receiver of the call.
    pub boolean_not_receiver: Option<ExprRef>,
    /// `callee.isEquals(session) && StrictEquals`: (single argument, `equalityBoundTypeOfParameter`).
    pub direct_equals: Option<(ExprRef, TypeId)>,
    /// `resolvedContractDescription` of the callee (or its `contractOwner()`).
    pub contract: Option<std::sync::Arc<ResolvedContract>>,
    /// `orderedArguments(callee)`: receiver, value arguments in parameter order, context
    /// arguments (and the rvalue of an assignment). `None` when the call has no argument mapping.
    pub ordered_arguments: Option<Vec<Option<ExprRef>>>,
    /// `getSubstitutor(...)` as a type parameter map (applied with `substitutorByMap`).
    pub substitution: Vec<(TypeParamId, TypeId)>,
}

/// Language features read by the analyzer (`LanguageFeature.X.isEnabled()`).
#[derive(Clone, Copy, Debug, Default)]
pub struct DfaFeatures {
    pub unstable_smartcast_on_delegated_properties: bool,
    pub allow_smart_casts_on_value_class_underlying_properties: bool,
    pub prohibit_not_null_smart_casts_based_on_flexible_components_in_equalities: bool,
    pub prohibit_illegal_not_null_smart_casts_in_equalities: bool,
    pub strict_equals: bool,
    pub dfa_boolean_variables: bool,
    pub infer_more_implications_from_boolean_expressions: bool,
}

/// Queries and callbacks of body resolution used by the data flow analyzer.
pub trait DfaHost {
    fn type_context(&self) -> TypeContext<'_>;
    fn features(&self) -> DfaFeatures;

    /// HIR of the file being resolved (for the syntactic `MiniCfgBuilder` and graph names).
    fn hir_file(&self) -> &HirFile;
    fn file_id(&self) -> FileId {
        self.hir_file().id
    }

    // ---------------------------------------------------------------- expressions

    fn shape(&self, e: ExprRef) -> ExprShape;
    /// The syntax node of an expression (`Src::NONE` when it has none).
    fn source_node(&self, e: ExprRef) -> ktrs_sema::hir::Src;
    /// `coneTypeOrNull` (`None` while unresolved).
    fn resolved_type(&self, e: ExprRef) -> Option<TypeId>;
    /// `resolvedType` (panics upstream when unresolved; hosts return an error type).
    fn type_of(&self, e: ExprRef) -> TypeId {
        self.resolved_type(e).unwrap_or_else(|| self.type_context().create_error_type("unresolved", None))
    }

    // ---------------------------------------------------------------- symbols

    /// `RealVariable.propertyStability`'s view of `symbol.fir`.
    fn variable_decl_info(&self, symbol: DfaSymbol) -> VariableDeclInfo;
    /// `symbol.fir.isInCurrentOrFriendModule(session)`.
    fn is_in_current_or_friend_module(&self, symbol: DfaSymbol) -> bool;
    /// `isValueClassUnderlyingPropertyWithAllowedSmartcast` without the language feature check.
    fn is_value_class_underlying_property(&self, symbol: DfaSymbol) -> bool;
    /// `returnTypeCalculator.tryCalculateReturnType(symbol)` of a local property.
    fn symbol_type(&self, symbol: CallableSymbol) -> TypeId;
    /// Symbol of a local property declared in the HIR (`None` before it was resolved).
    fn local_property_symbol(&self, decl: DeclKey) -> Option<CallableSymbol>;
    /// HIR declaration of a local property symbol (`symbol.fir`).
    fn local_property_decl(&self, symbol: CallableSymbol) -> Option<DeclKey>;
    /// `getSealedSiblings()` of the class of `type` (`conversionTypeRef.coneType.toRegularClassSymbol()`)
    /// or of an object symbol.
    fn sealed_siblings(&self, class: ClassId) -> Vec<DfaSymbol>;
    /// `getEnumSiblings()` of an enum entry.
    fn enum_siblings(&self, entry: CallableSymbol) -> Vec<DfaSymbol>;
    /// `visibilityChecker.isClassLikeVisible(...)` for a regular class
    /// (`LogicSystem.isAcceptableForSmartcast`). `None` when the class is not a regular class.
    fn is_class_visible_for_smartcast(&self, class: ClassId) -> Option<bool>;

    // ---------------------------------------------------------------- calls

    /// `processConditionalContract` inputs for a call/property access/assignment; `None` when
    /// the callee is not a function/property accessor (or not in BODY_RESOLVE).
    fn call_contract_info(&self, call: ExprRef) -> Option<CallContractInfo>;
    /// `equalsOverrideContractCalculator.computeFor(type) == SAFE_FOR_SMART_CAST`.
    fn equals_is_safe_for_smart_cast(&self, left_type: TypeId) -> bool;
    /// `calculateEqualityBoundType`.
    fn equality_bound_type(&self, left_type: TypeId) -> Option<TypeId>;
    /// `processBackingFieldAccess`: the type of an accessible explicit backing field.
    fn explicit_backing_field_type(&self, access: ExprRef) -> Option<TypeId>;
    /// `processEqualsParameterAccess`: `equalityBoundType` of an accessed value parameter.
    fn equality_bound_type_of_parameter_access(&self, access: ExprRef) -> Option<TypeId>;
    /// `appendNonFatalDiagnostics(ConeSmartcastToTypeVariable)`.
    fn report_smartcast_to_type_variable(&mut self, e: ExprRef);

    // ---------------------------------------------------------------- declarations

    /// `delegatedConstructor.calleeReference.toResolvedConstructorSymbol()` of a `this(...)`-delegating
    /// constructor, if it resolved to a constructor declared in the same class.
    fn this_delegation_target(&self, constructor: DeclKey) -> Option<DeclKey>;

    // ---------------------------------------------------------------- anonymous functions

    /// `FirAnonymousFunction.lastStatement()` as seen by `returnExpressionsOfAnonymousFunction`.
    fn anonymous_function_last_statement(&self, f: DeclKey) -> super::cfg::builder::LambdaLastStatement;
    /// `FirReturnExpression.result`.
    fn return_result(&self, ret: ExprRef) -> Option<ExprRef>;

    /// `anonymousFunction.invocationKind`.
    fn invocation_kind(&self, f: DeclKey) -> Option<super::contracts::EventOccurrencesRange>;
    fn inline_status(&self, f: DeclKey) -> InlineStatus;
    /// `function.lambdaArgumentParent`: the call the lambda is an argument of.
    fn lambda_argument_parent(&self, f: DeclKey) -> Option<ExprRef>;

    // ---------------------------------------------------------------- implicit receivers

    /// `receiverStack.implicitValues`: (bound symbol, original type).
    fn implicit_values(&self) -> Vec<(DfaSymbol, TypeId)>;
    /// `implicitUpdated`: `replaceImplicitValueType(symbol, smartCastedType)`.
    fn implicit_updated(&mut self, symbol: DfaSymbol, ty: TypeId);
}

/// HIR loop identity for the assignment analyzer (`FirLoop` is a fork key upstream).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct LoopKey {
    pub body: BodyId,
    pub expr: ExprId,
}
