//! Port of compiler/fir/checkers/src/org/jetbrains/kotlin/fir/analysis/checkers/declaration/
//! FirLargeArityFunctionImportChecker.kt (FirTooLargeFunctionImportChecker) and
//! expression/FirLargeArityFunctionCallableReferenceChecker.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.

use ktrs_sema::hir::{ExprKind, Source};
use ktrs_sema::name::ClassId;
use ktrs_sema::standard::FunctionTypeKind;

use crate::checkers::context::{CheckerContext, ExprNode, Reporter};

/// `FunctionTypeKind.KSuspendFunction.SAFEST_MAX_ARITY` (KT-81936).
const SAFEST_K_SUSPEND_MAX_ARITY: usize = 21;

/// `checkAndReportArityOf(classId, source)`; `CLASS_ID` renders the fully qualified name.
fn check_and_report_arity_of(class_id: ClassId, source: Source, reporter: &mut Reporter<'_>) {
    let Some(kind) = FunctionTypeKind::of_class_id(class_id) else { return };
    // `getArityIfAllowedOrNull`: the number after the prefix, at most `maxArity`.
    let declared = class_id.short_name().as_str()[kind.class_name_prefix().len()..].parse::<usize>().ok().filter(|a| *a <= kind.max_arity());
    match declared {
        None => reporter.report(source, "FUNCTION_TYPE_OF_TOO_LARGE_ARITY", vec![class_id.as_fq_name().as_string(), kind.max_arity().to_string()]),
        Some(arity) if kind == FunctionTypeKind::KSuspendFunction && arity > SAFEST_K_SUSPEND_MAX_ARITY => {
            reporter.report(source, "K_SUSPEND_FUNCTION_TYPE_OF_DANGEROUSLY_LARGE_ARITY", vec![class_id.as_fq_name().as_string(), SAFEST_K_SUSPEND_MAX_ARITY.to_string()])
        }
        Some(_) => {}
    }
}

/// `FirTooLargeFunctionImportChecker`: imports of function classes.
pub fn too_large_function_import_checker(ctx: &CheckerContext<'_>, reporter: &mut Reporter<'_>) {
    let (session, file_idx) = ctx.r.file_loc(ctx.file.id);
    let imports = crate::phases::imports::file_imports(ctx.r, session, file_idx);
    for import in &imports.imports {
        let Some(name) = import.imported_name() else { continue };
        check_and_report_arity_of(ClassId::top_level(import.package_fq_name, name), import.source, reporter);
    }
}

/// `FirLargeArityFunctionCallableReferenceChecker`: the type of a callable reference.
pub fn large_arity_function_callable_reference_checker(_ctx: &CheckerContext<'_>, e: &ExprNode<'_>, reporter: &mut Reporter<'_>) {
    let ExprKind::CallableReference { .. } = e.expr.kind else { return };
    let Some(class_id) = e.ty().and_then(|t| t.class_id()) else { return };
    check_and_report_arity_of(class_id, e.expr.source, reporter);
}
