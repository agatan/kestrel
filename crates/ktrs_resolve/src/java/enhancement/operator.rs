//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/declarations/
//! OperatorFunctionChecks.kt (`isOperator`) and the operator names of core/compiler.common/src/
//! org/jetbrains/kotlin/util/OperatorNameConventions.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Used by `FirSignatureEnhancement.updateIsOperatorFlagIfNeeded`: a Java method whose name and
//! signature fit an operator convention is an operator. Only the outcome is computed (no
//! diagnostics); `equals` needs no scope session there (the check passes, as upstream with
//! `scopeSession = null`).

use ktrs_sema::name::ClassId;
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ValueParam};
use ktrs_sema::types::{Projection, TypeId};
use ktrs_sema::typesystem::{AbstractTypeChecker, TypeContext};

enum Check {
    MemberOrExtension,
    MemberOrExtensionOrCompanionBlockMember,
    Member,
    AtLeast(usize),
    AtMost(usize),
    Exactly(usize),
    Single,
    None,
    NoDefaultAndVarargs,
    LastParameterNotDefaultOrVararg,
    IsKProperty,
    NonSuspend,
    ReturnsBoolean,
    ReturnsInt,
    ReturnsUnit,
    ReceiverIsSupertypeOfReturnType,
    /// `CollectionLiterals` is not enabled in any released language version.
    Unsupported,
}

use Check::*;

fn checks_for(name: &str) -> Option<&'static [Check]> {
    Some(match name {
        "get" => &[MemberOrExtension, AtLeast(1)],
        "set" => &[MemberOrExtension, AtLeast(2), LastParameterNotDefaultOrVararg],
        "getValue" => &[MemberOrExtension, NoDefaultAndVarargs, AtLeast(2), AtMost(2), IsKProperty, NonSuspend],
        "setValue" => &[MemberOrExtension, NoDefaultAndVarargs, AtLeast(3), AtMost(3), IsKProperty, NonSuspend],
        "provideDelegate" => &[MemberOrExtension, NoDefaultAndVarargs, Exactly(2), IsKProperty, NonSuspend],
        "invoke" => &[MemberOrExtensionOrCompanionBlockMember],
        "contains" => &[MemberOrExtension, Single, NoDefaultAndVarargs, ReturnsBoolean],
        "iterator" | "next" => &[MemberOrExtension, None],
        "hasNext" => &[MemberOrExtension, None, ReturnsBoolean],
        "equals" => &[Member],
        "compareTo" => &[MemberOrExtension, ReturnsInt, Single, NoDefaultAndVarargs],
        "times" | "plus" | "minus" | "div" | "rem" | "rangeTo" | "rangeUntil" => &[MemberOrExtension, Single, NoDefaultAndVarargs],
        "unaryPlus" | "unaryMinus" | "not" | "inv" => &[MemberOrExtension, None],
        "inc" | "dec" => &[MemberOrExtension, ReceiverIsSupertypeOfReturnType],
        "timesAssign" | "divAssign" | "remAssign" | "plusAssign" | "minusAssign" => &[MemberOrExtension, ReturnsUnit, Single, NoDefaultAndVarargs],
        "of" => &[Unsupported],
        n if n
            .strip_prefix("component")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit())) =>
        {
            &[MemberOrExtension, None]
        }
        _ => return Option::None,
    })
}

fn is_class(t: TypeId, ctx: TypeContext<'_>, id: ClassId) -> bool {
    let t = ctx.fully_expanded_type(t);
    !t.is_flexible() && t.class_id() == Some(id) && !t.is_marked_nullable()
}

/// `OperatorFunctionChecks.isOperator(function).isSuccess` for a function whose dispatch
/// receiver type is `dispatch_receiver` (`None` for static functions).
pub fn is_operator(ctx: TypeContext<'_>, f: CallableSymbol, dispatch_receiver: Option<TypeId>) -> bool {
    let d = f.data();
    if d.kind != CallableKind::Function {
        return false;
    }
    let Some(checks) = checks_for(d.id.name.as_str()) else { return false };
    let Some(sig) = d.signature.get() else { return false };
    let Some(return_type) = d.return_type.get().copied() else { return false };
    let params: &[ValueParam] = &sig.value_parameters;
    let ids = standard_class_ids();
    let status = d.status.get().copied();
    checks.iter().all(|c| match c {
        MemberOrExtension | MemberOrExtensionOrCompanionBlockMember => dispatch_receiver.is_some() || sig.receiver.is_some(),
        Member => dispatch_receiver.is_some(),
        AtLeast(n) => params.len() >= *n,
        AtMost(n) => params.len() <= *n,
        Exactly(n) => params.len() == *n,
        Single => params.len() == 1,
        None => params.is_empty(),
        NoDefaultAndVarargs => params.iter().all(|p| !p.has_default && p.vararg_element.is_none()),
        LastParameterNotDefaultOrVararg => params.last().is_some_and(|p| !p.has_default && p.vararg_element.is_none()),
        IsKProperty => params.get(1).is_some_and(|p| {
            let kproperty = TypeId::class(ids.kproperty, smallvec::smallvec![Projection::Star], false);
            AbstractTypeChecker::is_subtype_of_ctx(ctx, kproperty, p.ty, false)
        }),
        NonSuspend => !status.is_some_and(|s| s.has(sf::SUSPEND)),
        ReturnsBoolean => is_class(return_type, ctx, ids.boolean),
        ReturnsInt => is_class(return_type, ctx, ids.int),
        ReturnsUnit => is_class(return_type, ctx, ids.unit),
        ReceiverIsSupertypeOfReturnType => match sig.receiver.or(dispatch_receiver) {
            Some(r) => AbstractTypeChecker::is_subtype_of_ctx(ctx, return_type, r, false),
            Option::None => false,
        },
        Unsupported => false,
    })
}
