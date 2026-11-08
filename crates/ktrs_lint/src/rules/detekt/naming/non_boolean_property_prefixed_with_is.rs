//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/NonBooleanPropertyPrefixedWithIs.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};

const BOOLEAN_TYPES: &[&str] = &["kotlin.Boolean", "java.lang.Boolean", "java.util.concurrent.atomic.AtomicBoolean"];

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "NonBooleanPropertyPrefixedWithIs",
            rule_set: "naming",
            description: "Only boolean property names can start with `is` prefix.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| Box::new(NonBooleanPropertyPrefixedWithIs { meta: meta.clone(), allow_single_typed_generics: config.bool_or("allowSingleTypedGenerics", false) }),
    }
}

struct NonBooleanPropertyPrefixedWithIs {
    meta: RuleMeta,
    allow_single_typed_generics: bool,
}

impl Rule for NonBooleanPropertyPrefixedWithIs {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let Some(sem) = ctx.semantic() else { return };
        let t = ctx.tree;
        let mut declarations: Vec<_> = ctx.nodes(VALUE_PARAMETER).iter().copied().filter(|p| t.has_val_or_var(*p)).collect();
        declarations.extend(ctx.nodes(PROPERTY).iter().copied());
        declarations.sort();
        for d in declarations {
            let Some(name) = t.name(d) else { continue };
            if !(name.starts_with("is") && name.chars().nth(2).is_some_and(char::is_uppercase)) {
                continue;
            }
            let Some(raw) = sem.declaration(d).and_then(|s| s.return_type()) else { continue };
            // A function type's return type (the last type argument).
            let ty = if raw.is_function_type() { raw.arguments().last().and_then(|a| a.ty()).map(|x| sem.ty(x)).unwrap_or(raw) } else { raw };
            let Some(fq) = ty.class_symbol().map(|s| s.fq_name()) else { continue };
            if BOOLEAN_TYPES.contains(&fq.as_str()) {
                continue;
            }
            if self.allow_single_typed_generics {
                let args = ty.arguments();
                if let [arg] = &args[..] {
                    if arg.ty().and_then(|a| sem.ty(a).class_symbol()).is_some_and(|c| BOOLEAN_TYPES.contains(&c.fq_name().as_str())) {
                        continue;
                    }
                }
            }
            let type_name = fq.rsplit('.').next().unwrap_or("");
            ctx.report(d, format!("Non-boolean properties shouldn't start with 'is' prefix. Actual type of {name}: {type_name}"));
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/NonBooleanPropertyWithPrefixIsSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(should_not_detect_kotlin_boolean, "", r#"data class O (var isDefault: Boolean)"#, 0);
    typed_case!(should_not_detect_kotlin_boolean_nullable, "", r#"data class O (var isDefault: Boolean?)"#, 0);
    typed_case!(should_not_detect_kotlin_boolean_initialized, "", r#"data class O (var isDefault: Boolean = false)"#, 0);
    typed_case!(should_not_detect_java_boolean, "", r#"data class O (var isDefault: java.lang.Boolean)"#, 0);
    typed_case!(should_not_detect_atomicboolean, "", r#"import java.util.concurrent.atomic.AtomicBoolean
data class O (var isDefault: AtomicBoolean)"#, 0);
    typed_messages!(should_warn_about_primitive_types, "", r#"data class O (var isDefault: Int)"#, ["Non-boolean properties shouldn't start with 'is' prefix. Actual type of isDefault: Int"]);
    typed_case!(should_warn_about_inner_classes, "", r#"data class O (var isDefault: Inner) {
    class Inner
}"#, 1);
    typed_case!(should_not_detect_short_names, "", r#"class O (var `is`: Int)"#, 0);
    typed_case!(should_not_detect_titles_starting_with_is, "", r#"class O (var isengardTowerHeightInFeet: Int)"#, 0);
    typed_case!(should_not_detect_kotlin_boolean_2, "", r#"class O {
    var isDefault = false
}"#, 0);
    typed_case!(should_not_detect_kotlin_boolean_property_uninitialized, "", r#"class O {
    var isDefault: Boolean

    init {
        isDefault = true
    }
}"#, 0);
    typed_case!(should_not_detect_kotlin_boolean_nullable_2, "", r#"class O {
    var isDefault: Boolean? = null
}"#, 0);
    typed_case!(should_not_detect_java_boolean_2, "", r#"class O {
    var isDefault: java.lang.Boolean = java.lang.Boolean(false)
}"#, 0);
    typed_case!(should_not_detect_java_boolean_uninitialized, "", r#"class O {
     var isDefault: java.lang.Boolean

     init {
         isDefault = java.lang.Boolean(false)
     }
}"#, 0);
    typed_case!(should_not_detect_java_boolean_nullable, "", r#"class O {
    var isDefault: java.lang.Boolean? = null
}"#, 0);
    typed_case!(should_not_detect_atomicboolean_2, "", r#"import java.util.concurrent.atomic.AtomicBoolean
class O {
    var isDefault = AtomicBoolean()
}"#, 0);
    typed_case!(should_warn_about_primitive_types_in_class, "", r#"class O {
    var isDefault: Int = 0
}"#, 1);
    typed_case!(should_warn_about_inferred_primitive_types, "", r#"class O {
    var isDefault = 0
}"#, 1);
    typed_case!(should_warn_about_inferred_non_primitive_types, "", r#"class O {
    var isDefault = listOf(1, 2, 3)
}"#, 1);
    typed_case!(should_warn_about_inner_classes_2, "", r#"class O {
    var isDefault: Inner = Inner()

    class Inner
}"#, 1);
    typed_case!(should_not_detect_short_names_2, "", r#"class O {
    var `is`: Int = 0
}"#, 0);
    typed_case!(should_not_detect_titles_starting_with_is_2, "", r#"class O {
    var isengardTowerHeightInFeet: Int = 500
}"#, 0);
    typed_case!(should_warn_about_primitive_types_in_function, "", r#"fun f() {
    var isDefault: Int = 0
}"#, 1);
    typed_case!(should_not_detect_boolean_function, "", r#"class O {
    val isEnabled: () -> Boolean = { true }
}"#, 0);
    typed_case!(should_not_detect_boolean_function_with_parameter, "", r#"class O {
    val isEnabled: (String) -> Boolean = { true }
}"#, 0);
    typed_case!(issue_4674_should_handle_unknown_type_as_correct, "", r#"class Test {
    val isDebuggable get() = BuildConfig.DEBUG
}"#, 0);
    typed_case!(issue_4675_check_function_reference_type_parameter, "", r#"val isRemoved = suspend { null == null }

fun trueFun() = true
val isReferenceBoolean = ::trueFun"#, 0);
    typed_case!(report_stateflow_boolean_when_allowsingletypedgenerics_is_disabled, "allowSingleTypedGenerics: false", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: StateFlow<Boolean>
}"#, 1);
    typed_case!(dont_report_stateflow_boolean, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: StateFlow<Boolean>
}"#, 0);
    typed_case!(report_stateflow_string, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: StateFlow<String>
}"#, 1);
    typed_case!(don_t_report_inner_nullable_stateflow_boolean, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: StateFlow<Boolean?>
}"#, 0);
    typed_case!(don_t_report_outer_nullable_stateflow_boolean, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: StateFlow<Boolean>?
}"#, 0);
    typed_case!(report_multi_type_generic, "allowSingleTypedGenerics: true", r#"interface DataProvider<A, B>

interface Foo {
    val isBar: DataProvider<Boolean, Int>
}"#, 1);
    typed_case!(report_type_inheriting_from_single_arg_generic, "allowSingleTypedGenerics: true", r#"interface DataProvider<A>

class BooleanProvider : DataProvider<Boolean>

interface Foo {
    val isBar: BooleanProvider
}"#, 1);
    typed_case!(don_t_report_inferred_single_arg_generic, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.MutableStateFlow

class Foo {
    // no explicit type annotation
    val isBar = MutableStateFlow(false)

    // with explicit type annotation
    val isBaz: MutableStateFlow<Boolean> = MutableStateFlow(true)
}"#, 0);
    typed_case!(don_t_report_lambda_returning_single_arg_generic, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: () -> StateFlow<Boolean>
}"#, 0);
    typed_case!(don_t_report_lambda_with_parameter_returning_single_arg_generic, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

interface Foo {
    val isBar: (String) -> StateFlow<Boolean>
}"#, 0);
    typed_case!(don_t_report_atomicboolean_in_single_arg_generic, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow
import java.util.concurrent.atomic.AtomicBoolean

interface Foo {
    val isBar: StateFlow<AtomicBoolean>
}"#, 0);
    typed_case!(don_t_report_single_arg_generic_as_constructor_param, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

class Foo(val isBar: StateFlow<Boolean>)"#, 0);
    typed_case!(don_t_report_typealias_representing_single_arg_generic, "allowSingleTypedGenerics: true", r#"import kotlinx.coroutines.flow.StateFlow

typealias BoolStateFlow = StateFlow<Boolean>

interface Foo {
    val isBar: BoolStateFlow
}"#, 0);
    typed_case!(don_t_report_property_delegated_to_single_arg_boolean_generic, "allowSingleTypedGenerics: true", r#"import kotlin.reflect.KProperty

interface MutableState<T> {
    operator fun getValue(thisObj: Any?, property: KProperty<*>): T
    operator fun setValue(thisObj: Any?, property: KProperty<*>, value: T)
}

fun <T> mutableStateOf(value: T): MutableState<T> { TODO("stub") }

class Foo {
    // resolves to Boolean
    var isDelegatedBar by mutableStateOf(false)
    // resolves to MutableState<Boolean>
    var isDirectBar = mutableStateOf(false)
}"#, 0);
    typed_case!(don_t_report_delegated_property_from_multi_arg_boolean_generic, "allowSingleTypedGenerics: true", r#"import kotlin.reflect.KProperty

interface Bar<A, B> {
    operator fun getValue(thisObj: Any?, property: KProperty<*>): B
    operator fun setValue(thisObj: Any?, property: KProperty<*>, value: B)
}

class Foo(bar: Bar<Int, Boolean>) {
    // resolves to Boolean
    var isEnabled by bar
}"#, 0);

}
