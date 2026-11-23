//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirAnyTypeAliasChecker.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and
//! Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//! Not ported: EXPECTED_TYPEALIAS (multiplatform).

use ktrs_sema::hir::{DeclKind, Modifiers};
use ktrs_sema::symbols::{ClassLikeKind, TypeParamOwner};
use ktrs_sema::types::{TypeId, TypeKind, TypeParamId};

use crate::checkers::context::{CheckerContext, DeclNode, Reporter, Sym};
use crate::checkers::features::{supports, Feature, LocalTypeAliases, NestedTypeAliases, NullableNothingInReifiedPosition};
use crate::checkers::helpers::fully_expanded;
use crate::checkers::renderers::render_type;

/// `LanguageFeatureMessageRenderer(UNSUPPORTED)` (`presentableName`: the name split at capitals).
pub(crate) fn unsupported_feature_message(feature: Feature) -> String {
    let mut presentable = String::new();
    for c in feature.name.chars() {
        if c.is_ascii_uppercase() && !presentable.is_empty() {
            presentable.push(' ');
        }
        presentable.push(c.to_ascii_lowercase());
    }
    match feature.since {
        None => {
            // `@Enables` of the CLI arguments.
            let argument = if feature.name == LocalTypeAliases.name { "-Xlocal-type-aliases".to_string() } else { format!("-XXLanguage:+{}", feature.name) };
            format!("The feature \"{presentable}\" is experimental and should be enabled explicitly. This can be done by supplying the compiler argument '{argument}', but note that no stability guarantees are provided.")
        }
        Some(v) => format!("The feature \"{presentable}\" is only available since language version {}.{}", v.major, v.minor),
    }
}

/// `FirAnyTypeAliasChecker`.
pub fn any_type_alias_checker(ctx: &CheckerContext<'_>, d: &DeclNode<'_>, reporter: &mut Reporter<'_>) {
    let DeclKind::TypeAlias { expanded, is_local, .. } = &d.decl.kind else { return };
    let top_level = ctx.containing_declarations.is_empty();
    if !top_level {
        let feature = if *is_local { LocalTypeAliases } else { NestedTypeAliases };
        if !supports(ctx.language(), feature) {
            reporter.report(d.decl.source, "UNSUPPORTED_FEATURE", vec![unsupported_feature_message(feature)]);
        }
    }
    let Some(alias) = d.class() else { return };
    let type_ref = d.arena.type_ref(*expanded);
    let Some(expansion) = type_ref.ty.or_else(|| alias.data().alias_expansion.get().copied()) else { return };
    let fully = fully_expanded(ctx, expansion);
    // `checkTypeAliasExpansionCapturesOuterTypeParameters`.
    if !top_level && !d.decl.modifiers.has(Modifiers::INNER) {
        let mut outer: Vec<TypeParamId> = Vec::new();
        captured_outer_type_parameters(ctx, alias, fully, &mut outer);
        if !outer.is_empty() {
            let rendered: Vec<String> = outer.iter().map(|p| crate::checkers::symbol_renderer::symbol_with_containing_declaration(ctx.r, ctx.session, Sym::TypeParameter(*p))).collect();
            reporter.report(type_ref.source, "TYPEALIAS_EXPANSION_CAPTURES_OUTER_TYPE_PARAMETERS", vec![rendered.join(", ")]);
        }
    }
    if matches!(type_ref.kind, ktrs_sema::hir::TypeRefKind::Dynamic { .. }) {
        // `ConeDynamicType` (an error type here: dynamic is not supported on the JVM).
        reporter.report(type_ref.source, "TYPEALIAS_SHOULD_EXPAND_TO_CLASS", vec!["dynamic".into()]);
    } else if !ktrs_sema::typesystem::type_utils::has_error(fully) {
        let class = fully.class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).filter(|c| matches!(c.data().like, ClassLikeKind::Class(_)));
        // `annotationPlatformSupport.requiredAnnotations` (the default and the JVM component).
        const REQUIRED: [&str; 11] = [
            "kotlin/Deprecated",
            "kotlin/annotation/Target",
            "kotlin/DeprecatedSinceKotlin",
            "kotlin/SinceKotlin",
            "kotlin/IntroducedAt",
            "kotlin/WasExperimental",
            "java/lang/annotation/Target",
            "kotlin/jvm/JvmName",
            "java/lang/Deprecated",
            "kotlin/jvm/JvmRecord",
            "kotlin/jvm/JvmInline",
        ];
        if let Some(class) = class {
            if ctx.r.class_kind(class) == Some(ktrs_sema::hir::ClassKind::AnnotationClass) && REQUIRED.contains(&class.class_id().as_string().as_str()) {
                reporter.report_deprecation(type_ref.source, "TYPEALIAS_EXPANDS_TO_COMPILER_REQUIRED_ANNOTATION", vec![class.class_id().as_fq_name().as_string()], ctx.language());
            }
        }
        if class.is_none() || is_dynamic(fully) {
            // Not reported when the right-hand side is a type alias.
            let rhs_alias = expansion.attrs().abbreviation.unwrap_or(expansion).class_id().and_then(|id| ctx.r.class_like(ctx.session, id)).is_some_and(|c| c.data().like == ClassLikeKind::TypeAlias)
                || fully.attrs().abbreviation.is_some();
            if !rhs_alias {
                reporter.report(type_ref.source, "TYPEALIAS_SHOULD_EXPAND_TO_CLASS", vec![render_type(fully)]);
            }
        }
    }
    crate::checkers::expression::underscore::check_type_ref(ctx, d.arena, *expanded, Some(expansion), reporter);
    if crate::checkers::types::array_of_nothing::is_malformed_expanded_type(ctx, fully, supports(ctx.language(), NullableNothingInReifiedPosition)) {
        reporter.report(type_ref.source, "TYPEALIAS_EXPANDS_TO_ARRAY_OF_NOTHINGS", vec![render_type(fully)]);
    }
}

/// `ConeDynamicType`: the flexible type `Nothing..Any?` written `dynamic`.
fn is_dynamic(t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Flexible { lower, upper } if ktrs_sema::typesystem::type_utils::is_nothing(*lower) && upper.is_marked_nullable() && upper.class_id() == Some(ktrs_sema::standard::standard_class_ids().any))
}

/// `checkRecursively`: the type parameters in the expansion that the alias does not declare.
fn captured_outer_type_parameters(ctx: &CheckerContext<'_>, alias: ktrs_sema::symbols::ClassSymbol, t: TypeId, out: &mut Vec<TypeParamId>) {
    for argument in t.type_arguments().iter().filter_map(|a| a.type_or_none()) {
        captured_outer_type_parameters(ctx, alias, fully_expanded(ctx, argument), out);
    }
    let TypeKind::TypeParameter { param, .. } = t.kind() else { return };
    let own = matches!(param.data().owner.get(), Some(TypeParamOwner::TypeAlias(a)) | Some(TypeParamOwner::Class(a)) if *a == alias);
    if !own && !out.contains(param) {
        out.push(*param);
    }
}
