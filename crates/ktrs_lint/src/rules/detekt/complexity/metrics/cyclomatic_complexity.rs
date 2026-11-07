//! Port of detekt-metrics/src/main/kotlin/dev/detekt/metrics/CyclomaticComplexity.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;

pub const DEFAULT_NESTING_FUNCTIONS: &[&str] = &["run", "let", "apply", "with", "also", "use", "forEach", "isNotNull", "ifNull"];

/// `CyclomaticComplexity.Config`.
#[derive(Clone, Debug)]
pub struct CyclomaticConfig {
    pub ignore_simple_when_entries: bool,
    pub ignore_nesting_functions: bool,
    pub ignore_local_functions: bool,
    pub nesting_functions: Vec<String>,
}

impl Default for CyclomaticConfig {
    fn default() -> Self {
        CyclomaticConfig {
            ignore_simple_when_entries: false,
            ignore_nesting_functions: false,
            ignore_local_functions: false,
            nesting_functions: DEFAULT_NESTING_FUNCTIONS.iter().map(|s| (*s).to_owned()).collect(),
        }
    }
}

/// `CyclomaticComplexity.calculate(node)`: McCabe complexity of `node`'s subtree (a function or
/// a whole file), visiting it like detekt's visitor does.
pub fn calculate(t: &SyntaxTree, node: NodeId, config: &CyclomaticConfig) -> u32 {
    let mut complexity = 0;
    let end = t.node(node).subtree_end;
    let mut i = node.0;
    while i < end {
        let id = NodeId(i);
        let mut skip_children = false;
        match t.kind(id) {
            FUN => {
                // Functions of object literals are neither counted nor visited.
                if t.ancestor_of_kind(id, OBJECT_LITERAL).is_some() {
                    skip_children = true;
                } else {
                    complexity += 1;
                    let is_local = t.ancestor_of_kind(id, FUN).is_some();
                    skip_children = is_local && config.ignore_local_functions;
                }
            }
            BINARY_EXPRESSION if matches!(t.operation_token(id), Some(ELVIS | ANDAND | OROR)) => complexity += 1,
            CONTINUE | BREAK | IF | FOR | WHILE | DO_WHILE => complexity += 1,
            WHEN => {
                let entries = t
                    .children_of_kind(id, WHEN_ENTRY)
                    .filter(|e| !config.ignore_simple_when_entries || t.first_expression_child(*e).is_some_and(|x| t.kind(x) == BLOCK))
                    .count() as u32;
                complexity += if config.ignore_simple_when_entries && entries == 0 { 1 } else { entries };
            }
            TRY => complexity += t.children_of_kind(id, CATCH).count() as u32,
            CALL_EXPRESSION
                if !config.ignore_nesting_functions
                    && is_used_for_nesting(t, id, &config.nesting_functions)
                    && first_lambda_has_body(t, id) =>
            {
                complexity += 1
            }
            _ => {}
        }
        i = if skip_children { t.node(id).subtree_end } else { i + 1 };
    }
    complexity
}

/// `getCallNameExpression()?.text in names`.
pub(in crate::rules::detekt::complexity) fn is_used_for_nesting<S: AsRef<str>>(t: &SyntaxTree, call: NodeId, names: &[S]) -> bool {
    t.callee_expression(call)
        .filter(|c| t.kind(*c) == REFERENCE_EXPRESSION)
        .is_some_and(|c| names.iter().any(|n| n.as_ref() == t.node_text(c)))
}

/// `lambdaArguments.firstOrNull()?.getLambdaExpression()?.bodyExpression != null`.
pub(in crate::rules::detekt::complexity) fn first_lambda_has_body(t: &SyntaxTree, call: NodeId) -> bool {
    t.first_child_of_kind(call, LAMBDA_ARGUMENT).and_then(|a| t.lambda_argument_expression(a)).and_then(|l| t.body_expression(l)).is_some()
}

// Port of detekt-metrics/src/test/kotlin/dev/detekt/metrics/CyclomaticComplexitySpec.kt
#[cfg(test)]
mod tests {
    use ktrs_syntax::kind::SyntaxKind::FUN;
    use ktrs_syntax::{NodeId, SyntaxTree};

    use super::{calculate, CyclomaticConfig};
    use crate::psi::Psi;
    use crate::rules::detekt::test_util::trim_indent;

    const DEFAULT_FUNCTION_COMPLEXITY: u32 = 1;

    fn file_complexity(code: &str, config: CyclomaticConfig) -> u32 {
        let t = ktrs_syntax::parse_file(&trim_indent(code));
        calculate(&t, NodeId::ROOT, &config)
    }

    fn function_by_name(t: &SyntaxTree, name: &str) -> NodeId {
        let f = t.children_of_kind(NodeId::ROOT, FUN).next().expect("function");
        assert_eq!(t.name(f), Some(name));
        f
    }

    fn function_complexity(code: &str, config: CyclomaticConfig) -> u32 {
        let t = ktrs_syntax::parse_file(&trim_indent(code));
        calculate(&t, function_by_name(&t, "test"), &config)
    }

    #[test]
    fn counts_for_safe_navigation() {
        let actual = file_complexity(r#"fun test() = null as? String ?: """#, CyclomaticConfig::default());
        assert_eq!(actual, DEFAULT_FUNCTION_COMPLEXITY + 1);
    }

    #[test]
    fn counts_and_and_or_expressions() {
        let actual = file_complexity("fun test() = if (true || true && false) 1 else 0", CyclomaticConfig::default());
        assert_eq!(actual, DEFAULT_FUNCTION_COMPLEXITY + 3);
    }

    #[test]
    fn counts_while_continue_and_break() {
        let code = r#"
            fun test(i: Int) {
                var j = i
                while(true) { // 1
                    if (j == 5) { // 1
                        continue // 1
                    } else if (j == 2) { // 1
                        break // 1
                    } else {
                        j += i
                    }
                }
                println("finished")
            }
        "#;
        assert_eq!(file_complexity(code, CyclomaticConfig::default()), DEFAULT_FUNCTION_COMPLEXITY + 5);
    }

    const NESTING_CODE: &str = r#"
        fun test(i: Int) {
            (1..10).forEach { println(it) }
        }
    "#;

    #[test]
    fn counts_function_calls_used_for_nesting_by_default() {
        assert_eq!(file_complexity(NESTING_CODE, CyclomaticConfig::default()), DEFAULT_FUNCTION_COMPLEXITY + 1);
    }

    #[test]
    fn does_not_count_nesting_functions_when_ignored() {
        let config = CyclomaticConfig { ignore_nesting_functions: true, ..Default::default() };
        assert_eq!(file_complexity(NESTING_CODE, config), DEFAULT_FUNCTION_COMPLEXITY);
    }

    #[test]
    fn does_not_count_when_for_each_is_not_specified() {
        let config = CyclomaticConfig { nesting_functions: vec![], ..Default::default() };
        assert_eq!(file_complexity(NESTING_CODE, config), DEFAULT_FUNCTION_COMPLEXITY);
    }

    #[test]
    fn counts_them_when_for_each_is_specified() {
        let config = CyclomaticConfig { nesting_functions: vec!["forEach".to_owned()], ..Default::default() };
        assert_eq!(file_complexity(NESTING_CODE, config), DEFAULT_FUNCTION_COMPLEXITY + 1);
    }

    const LOCAL_FUNCTIONS_CODE: &str = r#"
        fun test(): String {
            fun local(flag: boolean) = if (flag) "a" else "b"
            return local(true)
        }
    "#;

    #[test]
    fn counts_local_functions_by_default() {
        assert_eq!(file_complexity(LOCAL_FUNCTIONS_CODE, CyclomaticConfig::default()), DEFAULT_FUNCTION_COMPLEXITY + 2);
    }

    #[test]
    fn counts_local_functions_as_one_when_ignored() {
        let config = CyclomaticConfig { ignore_local_functions: true, ..Default::default() };
        assert_eq!(file_complexity(LOCAL_FUNCTIONS_CODE, config), DEFAULT_FUNCTION_COMPLEXITY + 1);
    }

    #[test]
    fn ignore_simple_when_entries_false_counts_simple_when_branches_as_1() {
        let code = r#"
            fun test() {
                when (System.currentTimeMillis()) {
                    0 -> println("Epoch!")
                    1 -> println("1 past epoch.")
                    else -> println("Meh")
                }
            }
        "#;
        assert_eq!(function_complexity(code, CyclomaticConfig::default()), DEFAULT_FUNCTION_COMPLEXITY + 3);
    }

    #[test]
    fn ignore_simple_when_entries_false_counts_block_when_branches_as_1() {
        let code = r#"
            fun test() {
                when (System.currentTimeMillis()) {
                    0 -> {
                        println("Epoch!")
                    }
                    1 -> println("1 past epoch.")
                    else -> println("Meh")
                }
            }
        "#;
        assert_eq!(function_complexity(code, CyclomaticConfig::default()), DEFAULT_FUNCTION_COMPLEXITY + 3);
    }

    fn ignore_simple() -> CyclomaticConfig {
        CyclomaticConfig { ignore_simple_when_entries: true, ..Default::default() }
    }

    #[test]
    fn ignore_simple_when_entries_true_counts_a_when_with_only_simple_branches_as_1() {
        let code = r#"
            fun test() {
                when (System.currentTimeMillis()) {
                    0 -> println("Epoch!")
                    1 -> println("1 past epoch.")
                    else -> println("Meh")
                }
            }
        "#;
        assert_eq!(function_complexity(code, ignore_simple()), DEFAULT_FUNCTION_COMPLEXITY + 1);
    }

    #[test]
    fn ignore_simple_when_entries_true_does_not_count_simple_when_branches() {
        let code = r#"
            fun test() {
                when (System.currentTimeMillis()) {
                    0 -> {
                        println("Epoch!")
                        println("yay")
                    }
                    1 -> {
                        println("1 past epoch!")
                    }
                    else -> println("Meh")
                }
            }
        "#;
        assert_eq!(function_complexity(code, ignore_simple()), DEFAULT_FUNCTION_COMPLEXITY + 2);
    }

    #[test]
    fn ignore_simple_when_entries_true_counts_block_when_branches_as_1() {
        let code = r#"
            fun test() {
                when (System.currentTimeMillis()) {
                    0 -> {
                        println("Epoch!")
                        println("yay!")
                    }
                    1 -> {
                        println("1 past epoch.")
                        println("yay?")
                    }
                    2 -> println("shrug")
                    else -> println("Meh")
                }
            }
        "#;
        assert_eq!(function_complexity(code, ignore_simple()), DEFAULT_FUNCTION_COMPLEXITY + 2);
    }
}
