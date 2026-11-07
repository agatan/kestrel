//! Port of detekt-rules-coroutines/src/main/kotlin/dev/detekt/rules/coroutines/InjectDispatcher.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use ktrs_semantic::Semantic;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "InjectDispatcher",
            rule_set: "coroutines",
            description: "Don't hardcode dispatchers when creating new coroutines or calling `withContext`. Use dependency injection for dispatchers to make testing easier.",
            active_by_default: true,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(InjectDispatcher { meta: meta.clone(), dispatcher_names: config.str_list_or("dispatcherNames", &["IO", "Default", "Unconfined"]) }),
    }
}

struct InjectDispatcher {
    meta: RuleMeta,
    dispatcher_names: Vec<String>,
}

impl Rule for InjectDispatcher {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        for &e in ctx.nodes(REFERENCE_EXPRESSION) {
            let name = t.node_text(e);
            if !self.dispatcher_names.iter().any(|d| d == name) {
                continue;
            }
            if !sem.expression_type(e).is_some_and(|ty| ty.is_subtype_of("kotlinx.coroutines.CoroutineDispatcher")) {
                continue;
            }
            let used_as_parameter = t.strict_parent_of_kinds(e, &[VALUE_PARAMETER]).is_some() || t.strict_parent_of_kinds(e, &[CONSTRUCTOR_DELEGATION_CALL]).is_some();
            if used_as_parameter || is_receiver_not_injected(t, sem, e) {
                continue;
            }
            ctx.report(e, format!("Dispatcher {name} is used without dependency injection."));
        }
    }
}

/// `getReceiverExpression()` of a simple name: the receiver of the qualified expression it
/// is the selector of.
fn receiver_of(t: &SyntaxTree, e: NodeId) -> Option<NodeId> {
    let p = t.parent(e).filter(|p| matches!(t.kind(*p), DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION))?;
    (t.selector_expression(p) == Some(e)).then(|| t.receiver_expression(p)).flatten()
}

fn is_receiver_not_injected(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> bool {
    let Some(receiver) = receiver_of(t, e) else { return false };
    let Some(fqn) = sem.expression_type(receiver).and_then(|ty| ty.class_symbol()).map(|s| s.fq_name()) else { return false };
    let receiver_text = t.node_text(receiver);
    let type_text = |p: NodeId| t.type_reference(p).map(|r| t.node_text(r));
    let class = t.strict_parent_of_kinds(e, &[CLASS, OBJECT_DECLARATION]);
    if let Some(class) = class {
        // `findPropertyByName(receiver) as? KtParameter`, then any constructor parameter.
        let mut constructors: Vec<NodeId> = t.primary_constructor(class).into_iter().collect();
        constructors.extend(t.secondary_constructors(class));
        for c in constructors {
            for p in t.value_parameters(c) {
                if t.name(p) == Some(receiver_text) && type_text(p) == Some(fqn.as_str()) {
                    return true;
                }
            }
        }
    }
    let function = t.strict_parent_of_kinds(e, &[FUN]);
    function.is_some_and(|f| t.value_parameters(f).into_iter().any(|p| t.name(p) == Some(receiver_text) && type_text(p) == Some(fqn.as_str())))
}

// Port of detekt-rules-coroutines/src/test/kotlin/dev/detekt/rules/coroutines/InjectDispatcherSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(reports_when_dispatchers_is_used_inside_a_function, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.Dispatchers

fun useDispatchers() {
    runBlocking {
        launch(Dispatchers.IO) { }
    }
}"#, 1);
    typed_case!(does_not_report_when_dispatcher_is_used_as_a_function_parameter, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers

fun useDispatchers(dispatcher: CoroutineDispatcher = Dispatchers.IO) {
    runBlocking {
        launch(dispatcher) { }
    }
}"#, 0);
    typed_case!(does_not_report_when_dispatcher_is_used_as_a_constructor_parameter, "", r#"import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers

class MyRepository(dispatcher: CoroutineDispatcher = Dispatchers.IO)"#, 0);
    typed_case!(does_not_report_when_dispatcher_is_used_as_a_secondary_constructor_parameter, "", r#"import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers

class MyRepository(dispatcher: CoroutineDispatcher) {
    constructor() : this(Dispatchers.IO)
}"#, 0);
    typed_case!(does_not_report_when_dispatcher_is_used_as_a_property, "", r#"import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers

class MyRepository(private val dispatcher: CoroutineDispatcher = Dispatchers.IO)"#, 0);
    typed_case!(does_not_report_when_dispatcher_main_is_used, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.Dispatchers

fun useDispatchers() {
    runBlocking {
        launch(Dispatchers.Main) { }
    }
}"#, 0);
    typed_case!(reports_when_a_custom_dispatchers_class_is_used_inside_of_a_function, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher

interface IDispatchers {
    val IO: CoroutineDispatcher
}

@Suppress("InjectDispatcher")
object Dispatchers : IDispatchers {
    override val IO = kotlinx.coroutines.Dispatchers.IO
}

class DispatcherUser(private val dispatchers: Dispatchers) {
    fun dispatch() {
        runBlocking { launch(Dispatchers.IO) { } }
    }
}"#, 1);
    typed_case!(does_not_report_when_a_custom_dispatchers_class_is_used_as_a_function_parameter, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher

interface IDispatchers {
    val IO: CoroutineDispatcher
}

@Suppress("InjectDispatcher")
object Dispatchers : IDispatchers {
    override val IO = kotlinx.coroutines.Dispatchers.IO
}

fun useDispatchers(dispatchers: Dispatchers) {
    runBlocking {
        launch(dispatchers.IO) { }
    }
}"#, 0);
    typed_case!(does_not_report_when_a_custom_dispatchers_class_is_used_as_a_constructor_parameter, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher

interface IDispatchers {
    val IO: CoroutineDispatcher
}

@Suppress("InjectDispatcher")
object Dispatchers : IDispatchers {
    override val IO = kotlinx.coroutines.Dispatchers.IO
}

class MyRepository(dispatchers: Dispatchers) {
    init {
        runBlocking { launch(dispatchers.IO) { } }
    }
}"#, 0);
    typed_case!(does_not_report_when_a_custom_dispatchers_class_is_used_as_a_secondary_constructor_parameter, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher

interface IDispatchers {
    val IO: CoroutineDispatcher
}

@Suppress("InjectDispatcher")
object Dispatchers : IDispatchers {
    override val IO = kotlinx.coroutines.Dispatchers.IO
}

class MyRepository(dispatchers: Dispatchers) {
    constructor() : this(Dispatchers)
}"#, 0);
    typed_case!(does_not_report_when_a_custom_dispatchers_class_is_used_as_a_property, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher

interface IDispatchers {
    val IO: CoroutineDispatcher
}

@Suppress("InjectDispatcher")
object Dispatchers : IDispatchers {
    override val IO = kotlinx.coroutines.Dispatchers.IO
}

class DispatcherUser(private val dispatchers: Dispatchers) {
    fun dispatch() {
        runBlocking { launch(dispatchers.IO) { } }
    }
}"#, 0);
    typed_case!(does_not_report_when_a_custom_dispatchers_class_is_used_as_a_function_parameter_and_there_is_a_property_with_the_same_name_but_different_type, "", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.CoroutineDispatcher

interface IDispatchers {
    val IO: CoroutineDispatcher
}

@Suppress("InjectDispatcher")
object Dispatchers : IDispatchers {
    override val IO = kotlinx.coroutines.Dispatchers.IO
}

class DispatcherUser(private val dispatchers: String) {
    fun dispatch(dispatchers: Dispatchers) {
        runBlocking { launch(dispatchers.IO) { } }
    }
}"#, 0);
    typed_case!(reports_when_dispatcher_main_is_used, "dispatcherNames: ['Main', 'IO', 'Default', 'Confined']", r#"import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.Dispatchers

fun useDispatchers() {
    runBlocking {
        launch(Dispatchers.Main) { }
    }
}"#, 1);

}
