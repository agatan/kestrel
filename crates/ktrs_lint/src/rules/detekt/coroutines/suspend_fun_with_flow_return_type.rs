//! Port of detekt-rules-coroutines/src/main/kotlin/dev/detekt/rules/coroutines/SuspendFunWithFlowReturnType.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(SuspendFunWithFlowReturnType, "SuspendFunWithFlowReturnType", "coroutines", "The `suspend` modifier should not be used for functions that return a Coroutines Flow type. Flows are cold streams and invoking a function that returns one should not produce any side effects.", true, |ctx, sem, _meta| {
    let t = ctx.tree;
    for &f in ctx.nodes(FUN) {
        // `visitNamedFunction` does not call super (1.23.8 and 2.0): functions nested in
        // functions are not visited.
        if t.ancestor_of_kind(f, FUN).is_some() {
            continue;
        }
        let Some(suspend) = t.modifier(f, SUSPEND_KEYWORD) else { continue };
        let returns_flow = sem.declaration(f).and_then(|s| s.return_type()).is_some_and(|ty| ty.is_subtype_of("kotlinx.coroutines.flow.Flow"));
        if returns_flow {
            let n = t.node(suspend);
            ctx.report_range(f, n.start, n.end, "`suspend` function returns Coroutines Flow.");
        }
    }
});

// Port of detekt-rules-coroutines/src/test/kotlin/dev/detekt/rules/coroutines/SuspendFunWithFlowReturnTypeSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_when_top_level_suspend_function_has_explicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.yield

suspend fun flowValues(): Flow<Long> {
    yield()
    return flowOf(1L, 2L, 3L)
}

suspend fun stateFlowValues(): StateFlow<Long> {
    yield()
    return MutableStateFlow(value = 1L)
}

suspend fun mutableStateFlowValues(): MutableStateFlow<Long> {
    yield()
    return MutableStateFlow(value = 1L)
}"#, 3);
    typed_case!(reports_when_top_level_suspend_function_has_explicit_flow_return_type_and_star_import_used, "", r#"import kotlinx.coroutines.flow.*
import kotlinx.coroutines.yield

suspend fun flowValues(): Flow<Long> {
    yield()
    return flowOf(1L, 2L, 3L)
}

suspend fun stateFlowValues(): StateFlow<Long> {
    yield()
    return MutableStateFlow(value = 1L)
}

suspend fun mutableStateFlowValues(): MutableStateFlow<Long> {
    yield()
    return MutableStateFlow(value = 1L)
}"#, 3);
    typed_case!(reports_when_top_level_suspend_function_has_explicit_fqn_flow_return_type, "", r#"import kotlinx.coroutines.yield

suspend fun flowValues(): kotlinx.coroutines.flow.Flow<Long> {
    yield()
    return kotlinx.coroutines.flow.flowOf(1L, 2L, 3L)
}

suspend fun stateFlowValues(): kotlinx.coroutines.flow.StateFlow<Long> {
    yield()
    return kotlinx.coroutines.flow.MutableStateFlow(value = 1L)
}

suspend fun mutableStateFlowValues(): kotlinx.coroutines.flow.MutableStateFlow<Long> {
    yield()
    return kotlinx.coroutines.flow.MutableStateFlow(value = 1L)
}"#, 3);
    typed_case!(reports_when_top_level_suspend_function_has_implicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.MutableStateFlow

suspend fun flowValues() = flowOf(1L, 2L, 3L)
suspend fun mutableStateFlowValues() = MutableStateFlow(value = 1L)"#, 2);
    typed_case!(reports_when_interface_suspend_function_has_explicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

interface ValuesRepository {
    suspend fun flowValues(): Flow<Long>
    suspend fun stateFlowValues(): StateFlow<Long>
    suspend fun mutableStateFlowValues(): MutableStateFlow<Long>
}"#, 3);
    typed_case!(reports_when_class_suspend_function_has_explicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.yield

class ValuesRepository {
    suspend fun flowValues(): Flow<Long> {
        yield()
        return flowOf(1L, 2L, 3L)
    }

    suspend fun stateFlowValues(): StateFlow<Long> {
        yield()
        return MutableStateFlow(value = 1L)
    }

    suspend fun mutableStateFlowValues(): MutableStateFlow<Long> {
        yield()
        return MutableStateFlow(value = 1L)
    }
}"#, 3);
    typed_case!(reports_when_class_suspend_function_has_implicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.MutableStateFlow

class ValuesRepository {
    suspend fun flowValues() = flowOf(1L, 2L, 3L)
    suspend fun mutableStateFlowValues() = MutableStateFlow(value = 1L)
}"#, 2);
    typed_case!(reports_when_suspend_extension_function_has_explicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.yield

suspend fun Long.flowValues(): Flow<Long> {
    yield()
    return (0..this).asFlow()
}

suspend fun Long.stateFlowValues(): StateFlow<Long> {
    yield()
    return MutableStateFlow(value = this)
}

suspend fun Long.mutableStateFlowValues(): MutableStateFlow<Long> {
    yield()
    return MutableStateFlow(value = this)
}"#, 3);
    typed_case!(reports_when_suspend_extension_function_has_implicit_flow_return_type, "", r#"import kotlinx.coroutines.flow.asFlow
import kotlinx.coroutines.flow.MutableStateFlow

suspend fun Long.flowValues() = (0..this).asFlow()
suspend fun Long.mutableStateFlowValues() = MutableStateFlow(value = this)"#, 2);
    typed_case!(does_not_report_when_suspend_lambda_has_flow_return_type, "", r#"import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

fun doSomething1(block: suspend () -> Flow<Long>) {
    TODO()
}
fun doSomething2(block: suspend () -> StateFlow<Long>) {
    TODO()
}

fun doSomething3(block: suspend () -> MutableStateFlow<Long>) {
    TODO()
}"#, 0);
    typed_case!(does_not_report_when_suspend_functions_have_non_flow_return_types, "", r#"import kotlinx.coroutines.delay

suspend fun delayValue(value: Long): Long {
    delay(1_000L)
    return value
}

suspend fun delayValue2(value: Long) = value.apply { delay(1_000L) }

suspend fun Long.delayValue3(): Long {
    delay(1_000L)
    return this
}

suspend fun Long.delayValue4() = this.apply { delay(1_000L) }

interface ValueRepository {
    suspend fun getValue(): Long
}

class ValueRepository2 {
    suspend fun getValue(): Long {
        delay(1_000L)
        return 5L
    }
}

class ValueRepository3 {
    suspend fun getValue() = 5L.apply { delay(1_000L) }
}"#, 0);
    typed_case!(does_not_report_when_non_suspend_functions_have_flow_return_types, "", r#"import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

fun flowValues(): Flow<Long> {
    return flowOf(1L, 2L, 3L)
}

fun stateFlowValues(): StateFlow<Long> {
    return MutableStateFlow(value = 1L)
}

fun mutableStateFlowValues(): MutableStateFlow<Long> {
    return MutableStateFlow(value = 1L)
}"#, 0);

    // detekt-cli 1.23.8 reports neither: the visitor does not descend into named functions.
    typed_case!(does_not_report_functions_nested_in_functions, "", r#"import kotlinx.coroutines.flow.Flow

class T {
    fun test() {
        suspend fun local(): Flow<Int>? = null
        val o = object {
            suspend fun member(): Flow<Int>? = null
        }
        println(o)
    }
}"#, 0);
}

