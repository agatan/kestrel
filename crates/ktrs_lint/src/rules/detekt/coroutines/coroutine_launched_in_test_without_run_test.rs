//! Port of detekt's CoroutineLaunchedInTestWithoutRunTest (Apache-2.0, detekt contributors).
use std::collections::HashSet;
use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree, kind::SyntaxKind::*};
use crate::psi::Psi;

crate::simple_typed_rule!(CoroutineLaunchedInTestWithoutRunTest, "CoroutineLaunchedInTestWithoutRunTest", "coroutines", "Launching coroutines in tests without a `runTest` block could swallow exceptions. You should use `runTest` to avoid altering test results.", false, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &function in ctx.nodes(FUN) {
        let Some(body) = t.body_expression(function) else { continue };
        if !t.annotation_entries(function).iter().any(|a| t.annotation_type_reference(*a).is_some_and(|r| t.node_text(r).rsplit('.').next() == Some("Test"))) { continue; }
        if sem.call(body).is_some_and(|c| c.fq_name() == "kotlinx.coroutines.test.runTest") { continue; }
        if launches(t, sem, function, &mut HashSet::new()) {
            ctx.report(function, "Launching coroutines in tests without a `runTest` block.");
        }
    }
});

fn launches(t: &SyntaxTree, sem: Semantic<'_>, function: NodeId, seen: &mut HashSet<ktrs_semantic::SymbolHandle>) -> bool {
    let Some(symbol) = sem.declaration(function) else { return false };
    if !seen.insert(symbol.handle) { return false; }
    for node in t.descendants(function) {
        if t.kind(node) == DOT_QUALIFIED_EXPRESSION {
            if let (Some(receiver), Some(callee)) = (t.receiver_expression(node), t.callee_expression_if_any(node)) {
                if sem.expression_type(receiver).is_some_and(|ty| {
                    (ty.is_subtype_of("kotlinx.coroutines.CoroutineScope") && matches!(t.node_text(callee), "launch" | "async"))
                    || (ty.is_subtype_of("kotlinx.coroutines.flow.Flow") && t.node_text(callee) == "launchIn")
                }) { return true; }
            }
        }
        if let Some(call) = sem.call(node).filter(|c| c.kind() == ktrs_semantic::CallKind::Function) {
            let mut child_launches = false;
            call.symbol().inspect_declaration(&mut |tree, child, semantic| {
                if tree.kind(child) == FUN { child_launches = launches(tree, semantic, child, seen); }
            });
            if child_launches { return true; }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(reports_when_coroutine_is_launched_in_test_without_a_runtest_block_1, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(reports_when_two_coroutine_is_launched_in_a_test_as_one_violation_2, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.async

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }

        scope.async {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(reports_when_coroutine_is_deferred_in_test_without_a_runtest_block_3, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine in async`() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.async {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(reports_when_coroutine_is_launched_using_globalscope_in_test_without_a_runtest_block_4, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() {
        GlobalScope.launch {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(reports_when_coroutine_is_launched_using_globalscope_in_test_in_another_fun_without_a_runtest_block_5, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() {
        launchCoroutineInGlobalScope()
    }

    fun launchCoroutineInGlobalScope() {
        GlobalScope.launch {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(reports_when_coroutine_is_launched_in_test_with_a_runblocking_block_6, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runBlocking {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }

        Unit
    }
}"#, 1);
    typed_case!(reports_when_coroutine_is_launched_in_test_with_a_runblocking_block_in_another_function_7, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runBlocking {
        launchCoroutine()
    }

    fun launchCoroutine() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(reports_when_coroutine_is_launched_in_test_with_a_runblocking_block_in_a_recursive_function_8, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runBlocking {
        launchCoroutine()
    }

    fun launchCoroutine() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        launchCoroutine()

        scope.launch {
            throw Exception()
        }
    }
}"#, 1);
    typed_case!(no_reports_when_coroutine_is_launched_in_test_with_a_runtest_block_in_a_recursive_function_9, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runTest {
        launchCoroutine()
    }

    fun launchCoroutine() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        launchCoroutine()

        scope.launch {
            throw Exception()
        }
    }
}"#, 0);
    typed_case!(no_reports_when_coroutine_is_launched_not_in_a_test_with_a_runblocking_block_10, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    fun `test that launches a coroutine`() = runBlocking {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }

        Unit
    }
}"#, 0);
    typed_case!(no_reports_when_coroutine_is_launched_in_test_with_a_runtest_block_11, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runTest

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runTest {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }
    }
}"#, 0);
    typed_case!(no_reports_when_no_coroutine_is_launched_in_test_without_a_runtest_block_12, "", r#"class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() {
        assert(true)
    }
}"#, 0);
    typed_case!(funtraversehelper_correctly_caches_explored_functions_states_13, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runBlocking {
        launchCoroutineOne()
    }

    @Test
    fun `test that does not launch a coroutine`() = runBlocking {
        doNotLaunchCoroutineOne()
    }

    fun launchCoroutineOne() { launchCoroutineTwo() }
    fun launchCoroutineTwo() { launchCoroutineThree() }
    fun launchCoroutineThree() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }
    }

    fun doNotLaunchCoroutineOne() { doNotLaunchCoroutineTwo() }
    fun doNotLaunchCoroutineTwo() { doNotLaunchCoroutineThree() }
    fun doNotLaunchCoroutineThree() { return }
}"#, 1);
    typed_case!(reports_two_times_when_coroutine_is_launched_from_two_tests_without_runtest_block_14, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine one`() = runBlocking {
        launchCoroutine()
    }

    @Test
    fun `test that launches a coroutine two`() = runBlocking {
        launchCoroutine()
    }

    fun launchCoroutine() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        launchCoroutine()

        scope.launch {
            throw Exception()
        }
    }
}"#, 2);
    typed_case!(reports_correctly_coroutine_launches_in_deep_functions_15, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine`() = runBlocking {
        launchCoroutineOne()
    }

    @Test
    fun `test that launches a coroutine2`() = runBlocking {
        launchCoroutineTwo()
    }

    @Test
    fun `test that does not launch a coroutine`() = runBlocking {
        doNotLaunchCoroutineOne()
    }

    fun launchCoroutineOne() {
        launchCoroutineTwo()
    }

    fun launchCoroutineTwo() {
        launchCoroutineThree()
    }

    fun launchCoroutineThree() {
        launchCoroutineFour()
    }

    fun launchCoroutineFour() {
        val scope = CoroutineScope(Dispatchers.Unconfined)
        scope.launch {
            throw Exception()
        }
    }

    fun doNotLaunchCoroutineOne() {
        doNotLaunchCoroutineTwo()
    }

    fun doNotLaunchCoroutineTwo() {
        doNotLaunchCoroutineThree()
    }

    fun doNotLaunchCoroutineThree() {
        return
    }
}"#, 2);
    typed_case!(reports_correctly_scope_is_present_in_a_class_16, "", r#"import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

class ScopeHolder {
    val scope = CoroutineScope(Dispatchers.Unconfined)
}

class A {
    annotation class Test

    @Test
    fun `test that launches a coroutine using scope holder`() = runBlocking {
        val scopeHolder = ScopeHolder()
        scopeHolder.scope.launch {
            throw Exception()
        }
    }

    @Test
    fun `test that launches a coroutine using scope holder in another function`() = runBlocking {
        launchCoroutineWithScopeHolder()
    }

    fun launchCoroutineWithScopeHolder() {
        val scopeHolder = ScopeHolder()
        scopeHolder.scope.launch {
            throw Exception()
        }
    }
}"#, 2);
    typed_case!(reports_tc_where_flow_is_launched_using_launchin_7200_17, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.launchIn

annotation class Test

class TestCoroutineRunTest {
    @Test
    fun testFlowNoRunTest() {
        flowOf("foo", "bar").launchIn(GlobalScope)
    }
}"#, 1);
    typed_case!(reports_tc_where_flow_is_launched_using_launchin_in_other_function_18, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.launchIn

annotation class Test

class TestCoroutineRunTest {
    @Test
    fun testFlowNoRunTest() {
        launchFlow()
    }

    fun launchFlow() {
        flowOf("foo", "bar").launchIn(GlobalScope)
    }
}"#, 1);
    typed_case!(reports_tc_where_flow_is_collected_inside_globalscope_19, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch

annotation class Test

class TestCoroutineRunTest {
    @Test
    fun testFlowNoRunTest() {
        GlobalScope.launch {
            flowOf("foo", "bar").collect { println(it) }
        }
    }
}"#, 1);
    typed_case!(reports_tc_where_flow_is_collected_inside_globalscope_in_other_function_20, "", r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.launch

annotation class Test

class TestCoroutineRunTest {
    @Test
    fun testFlowNoRunTest() {
        launchFlow()
    }

    fun launchFlow() {
        GlobalScope.launch {
            flowOf("foo", "bar").collect { println(it) }
        }
    }
}"#, 1);
    #[test]
    fn reports_tc_where_flow_is_collected_in_globalscope_in_other_file_7192_21() {
        let code = r#"class TestCoroutineRunTest {
    @Test
    fun testNoRunTest() {
        TestCoroutineRunTestDetekt().testCoroutine()
    }
}"#;
        let file = r#"import kotlinx.coroutines.GlobalScope
import kotlinx.coroutines.launch

annotation class Test

class TestCoroutineRunTestDetekt {
    fun testCoroutine() {
        GlobalScope.launch {
            val foo = "foo"
            println(foo)
        }
    }
}"#;
        let Some(issues) = crate::rules::detekt::test_util::lint_typed_files(super::provider(), "", code, &[file]) else { return };
        assert_eq!(issues.len(), 1);
    }
}
