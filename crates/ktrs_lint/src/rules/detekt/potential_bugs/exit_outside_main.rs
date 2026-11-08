//! Port of detekt-rules-potential-bugs/src/main/kotlin/dev/detekt/rules/potentialbugs/ExitOutsideMain.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(ExitOutsideMain, "ExitOutsideMain", "potential-bugs", "Do not directly exit the process outside the `main` function. Throw an exception instead.", false, |ctx, sem, meta| {
    let t = ctx.tree;
    for &call in ctx.nodes(CALL_EXPRESSION) {
        if t.strict_parent_of_kinds(call, &[FUN]).is_some_and(|f| t.is_main_function(f)) {
            continue;
        }
        if is_calling(sem, call, &["kotlin.system.exitProcess", "java.lang.System.exit", "java.lang.Runtime.exit", "java.lang.Runtime.halt"]) {
            ctx.report(call, meta.description);
        }
    }
});

// Port of detekt-rules-potential-bugs/src/test/kotlin/dev/detekt/rules/potentialbugs/ExitOutsideMainSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_exitprocess_used_outside_main, "", r#"import kotlin.system.exitProcess
fun f() {
    exitProcess(0)
}"#, 1);
    typed_case!(reports_system_exit_used_outside_main, "", r#"fun f() {
    System.exit(0)
}"#, 1);
    typed_case!(reports_runtime_exit_used_outside_main, "", r#"fun f() {
    Runtime.getRuntime().exit(0)
}"#, 1);
    typed_case!(reports_runtime_halt_used_outside_main, "", r#"fun f() {
    Runtime.getRuntime().halt(0)
}"#, 1);
    typed_case!(does_not_report_exitprocess_used_in_main, "", r#"import kotlin.system.exitProcess
fun main() {
    exitProcess(0)
}"#, 0);
    typed_case!(does_not_report_system_exit_used_in_main, "", r#"fun main() {
    System.exit(0)
}"#, 0);
    typed_case!(reports_exitprocess_used_in_nested_function_in_main, "", r#"import kotlin.system.exitProcess
fun main() {
    fun exit() {
        exitProcess(0)
    }
}"#, 1);
    typed_case!(reports_system_exit_used_in_nested_function_in_main, "", r#"fun main() {
    fun exit() {
        System.exit(0)
    }
}"#, 1);

}
