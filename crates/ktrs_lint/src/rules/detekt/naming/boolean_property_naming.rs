//! Port of detekt-rules-naming/src/main/kotlin/dev/detekt/rules/naming/BooleanPropertyNaming.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

use crate::config::Config;
use crate::rule::{FileContext, Rule, RuleMeta, RuleProvider};
use crate::rules::detekt::common::JavaRegex;

pub fn provider() -> RuleProvider {
    RuleProvider {
        meta: RuleMeta {
            id: "BooleanPropertyNaming",
            rule_set: "naming",
            description: "Boolean property name should follow the naming convention set in detekt's configuration.",
            active_by_default: false,
            requires_types: true,
            autocorrect: false,
        },
        create: |meta, config: &Config| {
            let pattern = config.str_or("allowedPattern", "^(is|has|are)");
            let allowed_pattern = JavaRegex::new(&pattern).unwrap_or_else(|e| crate::rules::detekt::common::invalid_config(meta, "allowedPattern", e));
            Box::new(BooleanPropertyNaming { meta: meta.clone(), allowed_pattern, pattern })
        },
    }
}

struct BooleanPropertyNaming {
    meta: RuleMeta,
    allowed_pattern: JavaRegex,
    pattern: String,
}

impl Rule for BooleanPropertyNaming {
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
            let ty = sem.declaration(d).and_then(|s| s.return_type());
            let is_boolean = ty.is_some_and(|ty| ty.is_class("kotlin.Boolean") || ty.is_class("java.lang.Boolean"));
            if !is_boolean || t.has_modifier(d, CONST_KEYWORD) || self.allowed_pattern.contains_match_in(name) || t.is_override(d) {
                continue;
            }
            let message = format!("Boolean property name should match a {} pattern. Actual name is {name}", self.pattern);
            match t.name_identifier(d) {
                Some(n) => {
                    let r = t.node(n);
                    ctx.report_range(d, r.start, r.end, message);
                }
                None => ctx.report(d, message),
            }
        }
    }
}

// Port of detekt-rules-naming/src/test/kotlin/dev/detekt/rules/naming/BooleanPropertyNamingSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(should_warn_about_kotlin_boolean, "", r#"data class Test (var default: Boolean)"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_override, "", r#"interface Test {
    val default: Boolean
}

data class TestImpl (override var default: Boolean) : Test"#, 1);
    typed_case!(should_warn_about_kotlin_boolean_nullable, "", r#"data class Test (var default: Boolean?)"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_nullable_override, "", r#"interface Test {
    val default: Boolean?
}

data class TestImpl (override var default: Boolean?) : Test"#, 1);
    typed_case!(should_warn_about_kotlin_boolean_initialized, "", r#"data class Test (var default: Boolean = false)"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_initialized_override, "", r#"interface Test {
    val default: Boolean
}

data class TestImpl (override var default: Boolean = false) : Test"#, 1);
    typed_case!(should_warn_about_java_boolean, "", r#"data class Test (var default: java.lang.Boolean)"#, 1);
    typed_case!(should_not_warn_about_java_boolean_override_in_data_class, "", r#"interface Test {
    val default: java.lang.Boolean
}

data class TestImpl (override var default: java.lang.Boolean) : Test"#, 1);
    typed_case!(should_not_warn_about_java_boolean_override, "", r#"interface Test {
    val default: java.lang.Boolean
}

class TestImpl : Test {
    override val default: java.lang.Boolean = java.lang.Boolean(true)
}"#, 1);
    typed_case!(should_not_detect_primitive_types, "", r#"data class Test (var count: Int)"#, 0);
    typed_case!(should_not_detect_names_that_match_an_allowed_pattern, "", r#"data class Test (var isEnabled: Boolean, var hasDefault: Boolean)"#, 0);
    typed_case!(should_highlight_only_the_name, "", r#"data class Test(
    /**
     * True if the user's e-mail address has been verified; otherwise false.
     */
    @Deprecated("Don't use this", replaceWith = ReplaceWith("email_verified"))
    val emailVerified: Boolean?,
)"#, 1);
    typed_case!(should_warn_about_kotlin_boolean_2, "", r#"class Test {
    var default: Boolean = true
}"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_override_2, "", r#"interface Test {
    val default: Boolean
}

class TestImpl : Test {
    override var default: Boolean = true
}"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_if_it_is_a_constant_val, "", r#"object Test {
    const val CONSTANT_VAL_BOOLEAN = true
}"#, 0);
    typed_case!(should_warn_about_kotlin_boolean_nullable_2, "", r#"class Test {
    var default: Boolean? = null
}"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_nullable_override_2, "", r#"interface Test {
    val default: Boolean?
}

class TestImpl : Test {
    override var default: Boolean? = null
}"#, 1);
    typed_case!(should_warn_about_kotlin_boolean_initialized_2, "", r#"class Test {
    var default: Boolean = false
}"#, 1);
    typed_case!(should_not_warn_about_kotlin_boolean_initialized_override_2, "", r#"interface Test {
    val default: Boolean
}

class TestImpl : Test {
    override var default: Boolean = false
}"#, 1);
    typed_case!(should_warn_about_inferred_boolean_type, "", r#"class Test {
    var default = true
}"#, 1);
    typed_case!(should_not_warn_about_inferred_boolean_type_override, "", r#"interface Test {
    val default: Boolean
}

class TestImpl : Test {
    override var default = true
}"#, 1);
    typed_case!(should_warn_about_java_boolean_2, "", r#"class Test {
    var default: java.lang.Boolean = java.lang.Boolean(true)
}"#, 1);
    typed_case!(should_not_warn_about_java_boolean_override_2, "", r#"interface Test {
    val default: java.lang.Boolean
}

class TestImpl : Test {
    override var default: java.lang.Boolean = java.lang.Boolean(true)
}"#, 1);
    typed_case!(should_not_detect_primitive_types_2, "", r#"class Test {
    var count: Int = 0
}"#, 0);
    typed_case!(should_not_detect_names_that_match_an_allowed_pattern_2, "", r#"class Test {
    var isEnabled: Boolean = true
    var hasDefault: Boolean = true
}"#, 0);
    typed_case!(should_not_detect_names_that_match_an_allowed_pattern_from_config, "allowedPattern: '^(is|has|are|need)'", r#"class Test {
    var needReload: Boolean = true
}"#, 0);
    typed_case!(should_highlight_only_the_name_2, "", r#"class Test {
    /**
     * True if the user's e-mail address has been verified; otherwise false.
     */
    @Deprecated("Don't use this", replaceWith = ReplaceWith("email_verified"))
    var emailVerified: Boolean? = false
}"#, 1);

}
