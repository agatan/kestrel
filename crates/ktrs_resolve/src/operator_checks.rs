//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/declarations/
//! OperatorFunctionChecks.kt and the operator names of core/compiler.common/src/
//! org/jetbrains/kotlin/util/OperatorNameConventions.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust; a check is an enum variant.
//!
//! Used by `FirSignatureEnhancement.updateIsOperatorFlagIfNeeded` (a Java method whose name and
//! signature fit an operator convention is an operator; no scope session, so `equals` passes)
//! and by `FirOperatorModifierChecker`. Companion block members (experimental `CompanionBlocks`)
//! are not modeled: such functions fail the member checks.

use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ValueParam};
use ktrs_sema::types::{Projection, TypeId};
use ktrs_sema::typesystem::{AbstractTypeChecker, LanguageFeature, TypeContext};

use crate::member_scopes::{self, OverriddenKind, ScopeRef};

/// `OperatorDiagnostic`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OperatorDiagnostic {
    IllegalOperatorDiagnostic { message: String, deprecating_feature: Option<LanguageFeature> },
    Unsupported(LanguageFeature),
    ReturnTypeMismatchWithOuterClass { outer: ClassId, due_to_nullability: bool, due_to_flexibility: bool },
}

/// `CheckResult` of a named function (`AnonymousOperatorFunction` is the caller's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckResult {
    SuccessCheck,
    IllegalFunctionName,
    IllegalSignature(OperatorDiagnostic),
}

/// The scope session part of `isOperator(function, session, scopeSession)`: the containing
/// class of a member and its unsubstituted scope (`EqualsOverridesEqualsOfAny`).
#[derive(Clone, Copy)]
pub struct ContainingClassScope {
    pub class: ClassId,
    /// `containingClassSymbol is FirRegularClassSymbol` (not an anonymous object or enum entry).
    pub is_regular_class: bool,
    pub scope: ScopeRef,
}

enum Check {
    MemberOrExtension,
    MemberOrExtensionOrCompanionBlockMember,
    Member,
    NotExtension,
    NoContextParameters,
    NonSuspend,
    AtLeast(usize),
    Exactly(usize),
    AtMost(usize, LanguageFeature),
    Single,
    None,
    ReturnsBoolean,
    ReturnsInt,
    ReturnsUnit,
    OuterOfCompanionWhereDefined,
    NoDefaults,
    OnlyLastVararg,
    NoDefaultAndVarargs,
    IsKProperty,
    LastParameterNotDefaultOrVararg,
    ReceiverIsSupertypeOfReturnType,
    EqualsOverridesEqualsOfAny,
    FeatureIsSupported(LanguageFeature),
}

use Check::*;

const GET_SET_VALUE: LanguageFeature = LanguageFeature::ForbidGetSetValueWithTooManyParameters;

/// `checksByName` / `regexChecks`.
fn checks_for(name: &str) -> Option<&'static [Check]> {
    Some(match name {
        "get" => &[MemberOrExtension, AtLeast(1)],
        "set" => &[MemberOrExtension, AtLeast(2), LastParameterNotDefaultOrVararg],
        "getValue" => &[MemberOrExtension, NoDefaultAndVarargs, AtLeast(2), AtMost(2, GET_SET_VALUE), IsKProperty, NonSuspend],
        "setValue" => &[MemberOrExtension, NoDefaultAndVarargs, AtLeast(3), AtMost(3, GET_SET_VALUE), IsKProperty, NonSuspend],
        "provideDelegate" => &[MemberOrExtension, NoDefaultAndVarargs, Exactly(2), IsKProperty, NonSuspend],
        "invoke" => &[MemberOrExtensionOrCompanionBlockMember],
        "contains" => &[MemberOrExtension, Single, NoDefaultAndVarargs, ReturnsBoolean],
        "iterator" | "next" => &[MemberOrExtension, None],
        "hasNext" => &[MemberOrExtension, None, ReturnsBoolean],
        "equals" => &[Member, EqualsOverridesEqualsOfAny],
        "compareTo" => &[MemberOrExtension, ReturnsInt, Single, NoDefaultAndVarargs],
        // RANGE_TO, RANGE_UNTIL and BINARY_OPERATION_NAMES
        "times" | "plus" | "minus" | "div" | "rem" | "rangeTo" | "rangeUntil" => &[MemberOrExtension, Single, NoDefaultAndVarargs],
        // SIMPLE_UNARY_OPERATION_NAMES
        "unaryPlus" | "unaryMinus" | "not" | "inv" => &[MemberOrExtension, None],
        "inc" | "dec" => &[MemberOrExtension, ReceiverIsSupertypeOfReturnType],
        // ASSIGNMENT_OPERATIONS
        "timesAssign" | "divAssign" | "remAssign" | "plusAssign" | "minusAssign" => &[MemberOrExtension, ReturnsUnit, Single, NoDefaultAndVarargs],
        "of" => &[
            FeatureIsSupported(LanguageFeature::CollectionLiterals),
            NotExtension,
            NoContextParameters,
            NoDefaults,
            OnlyLastVararg,
            OuterOfCompanionWhereDefined,
        ],
        // COMPONENT_REGEX `component\d+`
        n if n.strip_prefix("component").is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) => &[MemberOrExtension, None],
        _ => return Option::None,
    })
}

fn illegal(message: impl Into<String>) -> OperatorDiagnostic {
    OperatorDiagnostic::IllegalOperatorDiagnostic { message: message.into(), deprecating_feature: Option::None }
}

fn plural(n: usize) -> &'static str {
    if n > 1 {
        "s"
    } else {
        ""
    }
}

fn is_class(t: TypeId, ctx: TypeContext<'_>, id: ClassId) -> bool {
    let t = ctx.fully_expanded_type(t);
    !t.is_flexible() && t.class_id() == Some(id) && !t.is_marked_nullable()
}

/// `OperatorFunctionChecks.isOperator` of a named function whose dispatch receiver type is
/// `dispatch_receiver` (`None` for top-level, local and static functions). `class_scope` is
/// `None` where upstream has no scope session.
pub fn check(ctx: TypeContext<'_>, f: CallableSymbol, dispatch_receiver: Option<TypeId>, class_scope: Option<ContainingClassScope>) -> CheckResult {
    let d = f.data();
    let Some(checks) = checks_for(d.id.name.as_str()) else { return CheckResult::IllegalFunctionName };
    let (Some(sig), Some(return_type)) = (d.signature.get(), d.return_type.get().copied()) else {
        panic!("operator check of {:?} before its signature is resolved", d.id)
    };
    let params: &[ValueParam] = &sig.value_parameters;
    let ids = standard_class_ids();
    let is_suspend = d.status.get().is_some_and(|s| s.has(sf::SUSPEND));
    for c in checks {
        let failure = match c {
            MemberOrExtension => (dispatch_receiver.is_none() && sig.receiver.is_none()).then(|| illegal("must be a member or an extension function")),
            MemberOrExtensionOrCompanionBlockMember => {
                (dispatch_receiver.is_none() && sig.receiver.is_none()).then(|| illegal("must be a member, an extension function or companion block member"))
            }
            Member => dispatch_receiver.is_none().then(|| illegal("must be a member function")),
            NotExtension => sig.receiver.is_some().then(|| illegal("must not have an extension receiver")),
            NoContextParameters => (!sig.context_parameters.is_empty()).then(|| illegal("must not have context parameters")),
            NonSuspend => is_suspend.then(|| illegal("must not be suspend")),
            AtLeast(n) => (params.len() < *n).then(|| illegal(format!("must have at least {n} value parameter{}", plural(*n)))),
            Exactly(n) => (params.len() != *n).then(|| illegal(format!("must have exactly {n} value parameters"))),
            AtMost(n, feature) => (params.len() > *n).then(|| OperatorDiagnostic::IllegalOperatorDiagnostic {
                message: format!("must have at most {n} value parameter{}", plural(*n)),
                deprecating_feature: Some(*feature),
            }),
            Single => (params.len() != 1).then(|| illegal("must have a single value parameter")),
            None => (!params.is_empty()).then(|| illegal("must have no value parameters")),
            ReturnsBoolean => (!is_class(return_type, ctx, ids.boolean)).then(|| illegal("must return 'Boolean'")),
            ReturnsInt => (!is_class(return_type, ctx, ids.int)).then(|| illegal("must return 'Int'")),
            ReturnsUnit => (!is_class(return_type, ctx, ids.unit)).then(|| illegal("must return 'Unit'")),
            OuterOfCompanionWhereDefined => outer_of_companion_where_defined(ctx, f, return_type),
            NoDefaults => params.iter().any(|p| p.has_default).then(|| illegal("must not have parameters with default values")),
            OnlyLastVararg => params
                .iter()
                .rev()
                .skip(1)
                .any(|p| p.vararg_element.is_some())
                .then(|| illegal("must not have vararg parameters other than the last one")),
            NoDefaultAndVarargs => params.iter().find_map(|p| {
                if p.has_default {
                    Some(illegal("must not have parameters with default values"))
                } else if p.vararg_element.is_some() {
                    Some(illegal("must not have varargs"))
                } else {
                    Option::None
                }
            }),
            IsKProperty => {
                let ok = params.get(1).is_some_and(|p| {
                    let kproperty = TypeId::class(ids.kproperty, smallvec::smallvec![Projection::Star], false);
                    // `errorTypesEqualToAnything = true`
                    p.ty.is_error() || AbstractTypeChecker::is_subtype_of_ctx(ctx, kproperty, p.ty, false)
                });
                (!ok).then(|| illegal("second parameter must be of type KProperty<*> or its supertype"))
            }
            LastParameterNotDefaultOrVararg => (!params.last().is_some_and(|p| !p.has_default && p.vararg_element.is_none()))
                .then(|| illegal("last parameter must not have a default value or be a vararg")),
            ReceiverIsSupertypeOfReturnType => {
                let ok = sig.receiver.or(dispatch_receiver).is_some_and(|r| AbstractTypeChecker::is_subtype_of_ctx(ctx, return_type, r, false));
                (!ok).then(|| illegal("receiver must be a supertype of the return type"))
            }
            EqualsOverridesEqualsOfAny => class_scope.and_then(|c| equals_overrides_equals_of_any(f, c)),
            FeatureIsSupported(feature) => (!ctx.env.supports_feature(*feature)).then_some(OperatorDiagnostic::Unsupported(*feature)),
        };
        if let Some(diagnostic) = failure {
            return CheckResult::IllegalSignature(diagnostic);
        }
    }
    CheckResult::SuccessCheck
}

/// `OperatorFunctionChecks.isOperator(function).isSuccess` for a function whose dispatch
/// receiver type is `dispatch_receiver` (`None` for static functions), without scope session.
pub fn is_operator(ctx: TypeContext<'_>, f: CallableSymbol, dispatch_receiver: Option<TypeId>) -> bool {
    f.data().kind == CallableKind::Function && check(ctx, f, dispatch_receiver, Option::None) == CheckResult::SuccessCheck
}

/// `Checks.EqualsOverridesEqualsOfAny` (`CustomEqualsInValueClasses` is not enabled in any
/// released language version and not modeled).
fn equals_overrides_equals_of_any(f: CallableSymbol, c: ContainingClassScope) -> Option<OperatorDiagnostic> {
    let any = standard_class_ids().any;
    member_scopes::prewarm(c.scope, OverriddenKind::Function, f.name());
    let overrides_any = member_scopes::any_overridden_of(c.scope, OverriddenKind::Function, f, |o| member_scopes::containing_class_lookup_tag(o) == Some(any));
    if overrides_any || c.class == any {
        return Option::None;
    }
    Some(OperatorDiagnostic::IllegalOperatorDiagnostic {
        message: "must override 'equals()' in Any".into(),
        deprecating_feature: (!c.is_regular_class).then_some(LanguageFeature::ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects),
    })
}

/// `Checks.Returns.outerOfCompanionWhereDefined` (companion block members are not modeled).
fn outer_of_companion_where_defined(ctx: TypeContext<'_>, f: CallableSymbol, return_type: TypeId) -> Option<OperatorDiagnostic> {
    let outer = f
        .data()
        .dispatch_class
        .filter(|c| ctx.env.class_info(*c).is_some_and(|i| i.status.has(sf::COMPANION)))
        .and_then(|c| c.outer());
    let Some(outer) = outer else { return Some(illegal("must be a member of companion")) };
    let return_type = ctx.fully_expanded_type(return_type);
    let lower = return_type.lower_bound_if_flexible();
    if lower.is_error() {
        return Option::None;
    }
    let mismatch = |due_to_nullability, due_to_flexibility| Some(OperatorDiagnostic::ReturnTypeMismatchWithOuterClass { outer, due_to_nullability, due_to_flexibility });
    if lower.class_id() != Some(outer) {
        mismatch(false, false)
    } else if lower.is_marked_nullable() {
        mismatch(true, false)
    } else if return_type.is_flexible() {
        mismatch(false, true)
    } else {
        Option::None
    }
}
