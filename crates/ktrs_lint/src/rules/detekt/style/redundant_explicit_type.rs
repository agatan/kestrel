//! Port of detekt RedundantExplicitType.kt (Apache-2.0).
use crate::psi::Psi;
use ktrs_syntax::kind::SyntaxKind::*;
crate::simple_typed_rule!(
    RedundantExplicitType,
    "RedundantExplicitType",
    "style",
    "Type does not need to be stated explicitly and can be removed.",
    false,
    |ctx, sem, _meta| {
        let t = ctx.tree;
        for &property in ctx.nodes(PROPERTY) {
            if !t.is_local(property) {
                continue;
            }
            let (Some(reference), Some(initializer)) =
                (t.type_reference(property), t.initializer(property))
            else {
                continue;
            };
            let Some(ty) = sem.type_reference(reference) else {
                continue;
            };
            if ty.abbreviation().is_some() {
                continue;
            }
            let text = t.node_text(initializer);
            let redundant = match t.kind(initializer) {
                BOOLEAN_CONSTANT => ty.is_boolean(),
                CHARACTER_CONSTANT => ty.is_class("kotlin.Char"),
                INTEGER_CONSTANT => ty.is_class(if text.ends_with('L') {
                    "kotlin.Long"
                } else {
                    "kotlin.Int"
                }),
                FLOAT_CONSTANT => ty.is_class(if text.ends_with(['f', 'F']) {
                    "kotlin.Float"
                } else {
                    "kotlin.Double"
                }),
                STRING_TEMPLATE => ty.is_string(),
                REFERENCE_EXPRESSION => t.node_text(reference) == text,
                CALL_EXPRESSION => t
                    .callee_expression(initializer)
                    .is_some_and(|c| t.node_text(reference) == t.node_text(c)),
                _ => false,
            };
            if redundant {
                ctx.report(
                    t.name_identifier(property).unwrap_or(property),
                    "Type does not need to be stated explicitly and can be removed.",
                );
            }
        }
    }
);

#[cfg(test)]
mod tests {
    use crate::typed_case;
    typed_case!(
        typealias_abbreviation,
        "",
        r#"typealias Name = String
fun f() { val name: Name = "hello" }"#,
        0
    );
    // reports explicit type for boolean
    typed_case!(
        upstream_1,
        "",
        r###"fun function() {
    val x: Boolean = true
}"###,
        1
    );
    // reports explicit type for integer
    typed_case!(
        upstream_2,
        "",
        r###"fun function() {
    val x: Int = 3
}"###,
        1
    );
    // reports explicit type for long
    typed_case!(
        upstream_3,
        "",
        r###"fun function() {
    val x: Long = 3L
}"###,
        1
    );
    // reports explicit type for float
    typed_case!(
        upstream_4,
        "",
        r###"fun function() {
    val x: Float = 3.0f
}"###,
        1
    );
    // reports explicit type for double
    typed_case!(
        upstream_5,
        "",
        r###"fun function() {
    val x: Double = 3.0
}"###,
        1
    );
    // reports explicit type for char
    typed_case!(
        upstream_6,
        "",
        r###"fun function() {
    val x: Char = 'f'
}"###,
        1
    );
    // reports explicit type for string template
    typed_case!(
        upstream_7,
        "",
        r###"fun function() {
    val x = 3
    val y: String = "$x"
}"###,
        1
    );
    // reports explicit type for name reference expression
    typed_case!(
        upstream_8,
        "",
        r###"object Test

fun foo() {
    val o: Test = Test
}"###,
        1
    );
    // reports explicit type for call expression
    typed_case!(
        upstream_9,
        "",
        r###"interface Person {
    val firstName: String
}

class TallPerson(override val firstName: String, val height: Int): Person

fun tallPerson() {
    val t: TallPerson = TallPerson("first", 3)
}"###,
        1
    );
    // does not report explicit type for call expression when type is an interface
    typed_case!(
        upstream_10,
        "",
        r###"interface Person {
    val firstName: String
}

class TallPerson(override val firstName: String, val height: Int): Person

fun tallPerson() {
    val t: Person = TallPerson("first", 3)
}"###,
        0
    );
}
