//! Port of compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/analysis/checkers/
//! declaration/FirOperatorModifierChecker.kt from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust. The checks are [`crate::operator_checks`].

use ktrs_sema::hir::{DeclKind, Modifiers, Source, Src};
use ktrs_sema::typesystem::LanguageFeature;
use ktrs_syntax::kind::SyntaxKind;
use ktrs_syntax::NodeId;

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::member_scopes;
use crate::operator_checks::{self, CheckResult, ContainingClassScope, OperatorDiagnostic};

/// `FirOperatorModifierChecker`.
pub fn operator_modifier_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    // Only an explicit `operator` (not the one implied by an overridden operator).
    if !d.decl.modifiers.has(Modifiers::OPERATOR) {
        return;
    }
    let result = match &d.decl.kind {
        DeclKind::Function(_) => {
            let Some(Sym::Callable(f)) = d.symbol else { return };
            let dispatch_class = f.data().dispatch_class;
            let class = ctx.containing_class().filter(|c| matches!(c.symbol, Some(Sym::Class(s)) if Some(s.data().class_id) == dispatch_class));
            let class_scope = class.and_then(|c| {
                let Some(Sym::Class(s)) = c.symbol else { return None };
                let is_regular_class = matches!(c.decl.kind, DeclKind::Class(_));
                // kotlinc 2.4.0 and 2.4.10 do not check `equals` of anonymous objects and enum
                // entries; 2.4.21 does (a warning until ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects,
                // 2.5). Both probed; 2.4.20 was not available, the boundary is assumed there.
                if !is_regular_class && ctx.settings.compiler_before_release(2, 4, 20) {
                    return None;
                }
                let phase = ctx.bodies.phase()?;
                Some(ContainingClassScope {
                    class: s.data().class_id,
                    is_regular_class,
                    scope: phase.scope_session(ctx.session).unsubstituted_scope(s),
                })
            });
            let dispatch_receiver = class.and_then(|c| match c.symbol {
                Some(Sym::Class(s)) => Some(f.data().dispatch_receiver_type.unwrap_or_else(|| member_scopes::default_type(s))),
                _ => None,
            });
            ctx.with_types(|t| operator_checks::check(t, f, dispatch_receiver, class_scope))
        }
        DeclKind::AnonymousFunction(_) => {
            reporter.report(d.decl.source, "INAPPLICABLE_OPERATOR_MODIFIER", vec!["anonymous function".into()]);
            return;
        }
        _ => return,
    };
    match result {
        CheckResult::SuccessCheck => {}
        CheckResult::IllegalFunctionName => reporter.report(d.decl.source, "INAPPLICABLE_OPERATOR_MODIFIER", vec!["illegal function name".into()]),
        CheckResult::IllegalSignature(e) => report_operator_diagnostic(ctx, d, e, reporter),
    }
}

/// `mapOperatorDiagnostic`.
fn report_operator_diagnostic(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, e: OperatorDiagnostic, reporter: &mut Reporter<'_>) {
    let source = d.decl.source;
    match e {
        OperatorDiagnostic::IllegalOperatorDiagnostic { message, deprecating_feature: Some(feature) } if !ctx.language().supports(feature) => {
            reporter.report(source, "INAPPLICABLE_OPERATOR_MODIFIER_WARNING", vec![message, deprecation_warning_suffix(feature)]);
        }
        OperatorDiagnostic::IllegalOperatorDiagnostic { message, .. } => reporter.report(source, "INAPPLICABLE_OPERATOR_MODIFIER", vec![message]),
        OperatorDiagnostic::Unsupported(feature) => {
            let Some(modifier) = operator_keyword(ctx, d) else { return };
            reporter.report(modifier, "UNSUPPORTED_FEATURE", vec![unsupported_feature_message(feature)]);
        }
        OperatorDiagnostic::ReturnTypeMismatchWithOuterClass { outer, due_to_nullability, due_to_flexibility } => {
            if due_to_nullability {
                reporter.report(source, "NULLABLE_RETURN_TYPE_OF_OPERATOR_OF", vec![]);
            } else if due_to_flexibility {
                reporter.report(source, "POTENTIALLY_NULLABLE_RETURN_TYPE_OF_OPERATOR_OF", vec![]);
            } else {
                reporter.report(source, "RETURN_TYPE_MISMATCH_OF_OPERATOR_OF", vec![outer.short_name().as_str().into()]);
            }
        }
    }
}

/// The `operator` keyword of the declaration's modifier list.
fn operator_keyword(ctx: &CheckerContext<'_>, d: &DeclNode<'_>) -> Option<Source> {
    if d.decl.source.node.is_none() {
        return None;
    }
    let list = ctx.tree.first_child_of_kind(NodeId(d.decl.source.node.0), SyntaxKind::MODIFIER_LIST)?;
    let keyword = ctx.tree.first_child_of_kind(list, SyntaxKind::OPERATOR_KEYWORD)?;
    Some(Source::real(Src(keyword.0)))
}

/// `LanguageFeature` metadata used by the renderers of the features this checker reports.
fn feature_info(feature: LanguageFeature) -> (&'static str, Option<&'static str>, &'static str) {
    // (upstream name, sinceVersion, issue)
    match feature {
        LanguageFeature::ForbidGetSetValueWithTooManyParameters => ("ForbidGetSetValueWithTooManyParameters", Some("2.4"), "KTLC-289"),
        LanguageFeature::ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects => ("ForbidOperatorEqualsInEnumEntriesAndAnonymousObjects", Some("2.5"), "KT-86143"),
        LanguageFeature::CollectionLiterals => ("CollectionLiterals", None, "KT-80489"),
        LanguageFeature::CompanionBlocksAndExtensions => ("CompanionBlocksAndExtensions", None, "KT-11968"),
        LanguageFeature::NameBasedDestructuring => ("NameBasedDestructuring", Some("2.5"), "KT-19627"),
        LanguageFeature::ExplicitContextArguments => ("ExplicitContextArguments", Some("2.5"), "KT-81684"),
        _ => panic!("no renderer metadata for {feature:?}"),
    }
}

/// The compiler argument that enables `feature` (`@Enables` of the CLI arguments), when it has
/// its own; otherwise `-XXLanguage:+<name>`.
fn enabling_argument(feature: LanguageFeature) -> Option<&'static str> {
    match feature {
        LanguageFeature::CollectionLiterals => Some("-Xcollection-literals"),
        LanguageFeature::CompanionBlocksAndExtensions => Some("-Xcompanion-blocks-and-extensions"),
        _ => None,
    }
}

/// `FirDiagnosticRenderers.DEPRECATING_FEATURE` (`appendDeprecationWarningSuffix`).
fn deprecation_warning_suffix(feature: LanguageFeature) -> String {
    let (_, since, issue) = feature_info(feature);
    let version = match since {
        Some(v) => format!("in language version {v}"),
        None => "in a future release".into(),
    };
    // The text released kotlinc 2.4.21 prints (INAPPLICABLE_OPERATOR_MODIFIER_WARNING, KT-86143).
    format!("This will become an error {version}. See https://youtrack.jetbrains.com/issue/{issue}.")
}

/// `LanguageFeatureMessageRenderer(UNSUPPORTED)` of a feature that is not enabled by default
/// (`presentableName`: the name split at capitals, lowercased).
pub(crate) fn unsupported_feature_message(feature: LanguageFeature) -> String {
    let (name, since, _) = feature_info(feature);
    unsupported_feature_message_of(name, since, enabling_argument(feature))
}

/// [`unsupported_feature_message`] of an upstream feature by its name, `sinceVersion` and its own
/// compiler argument, for features the checkers only name in this message.
pub(crate) fn unsupported_feature_message_of(name: &str, since: Option<&str>, enabling_argument: Option<&str>) -> String {
    let mut presentable = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !presentable.is_empty() {
            presentable.push(' ');
        }
        presentable.push(c.to_ascii_lowercase());
    }
    match since {
        None => {
            let argument = enabling_argument.map_or_else(|| format!("-XXLanguage:+{name}"), str::to_string);
            format!(
                "The feature \"{presentable}\" is experimental and should be enabled explicitly. This can be done by supplying the compiler argument '{argument}', but note that no stability guarantees are provided."
            )
        }
        Some(v) => format!("The feature \"{presentable}\" is only available since language version {v}"),
    }
}
