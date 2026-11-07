//! Port of detekt-rules-performance/src/main/kotlin/dev/detekt/rules/performance/ArrayPrimitive.kt
//! from detekt (Copyright detekt contributors, Apache License 2.0). Modified: translated to Rust.

#[allow(unused_imports)]
use ktrs_syntax::kind::SyntaxKind::*;

#[allow(unused_imports)]
use crate::psi::Psi;
#[allow(unused_imports)]
use crate::rules::detekt::typed_util::*;

crate::simple_typed_rule!(ArrayPrimitive, "ArrayPrimitive", "performance", "Using `Array<Primitive>` leads to implicit boxing and a performance hit.", true, |ctx, sem, meta| {
    let t = ctx.tree;
    let is_array_primitive = |ty: Option<ktrs_semantic::Type<'_>>| ty.is_some_and(|ty| ty.class_symbol().is_some_and(|c| c.fq_name() == "kotlin.Array") && ty.argument(0).is_some_and(|e| e.is_primitive()));
    for &call in ctx.nodes(CALL_EXPRESSION) {
        if !matches!(t.callee_expression(call).map(|c| t.node_text(c)), Some("arrayOf" | "emptyArray")) {
            continue;
        }
        let returns = sem.call(call).filter(|c| c.kind() == ktrs_semantic::CallKind::Function).and_then(|c| c.return_type());
        if is_array_primitive(returns) {
            ctx.report(call, meta.description);
        }
    }
    // `visitNamedDeclaration` of callable declarations: their type and receiver type references.
    let mut decls: Vec<_> = [FUN, PROPERTY, VALUE_PARAMETER, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, DESTRUCTURING_DECLARATION_ENTRY].iter().flat_map(|k| ctx.nodes(*k).iter().copied()).collect();
    decls.sort();
    for d in decls {
        for r in [t.type_reference(d), t.receiver_type_reference(d)].into_iter().flatten() {
            for n in std::iter::once(r).chain(t.descendants(r)).filter(|n| t.kind(*n) == TYPE_REFERENCE).collect::<Vec<_>>() {
                if is_array_primitive(sem.type_reference(n)) {
                    ctx.report(n, meta.description);
                }
            }
        }
    }
});

// Port of detekt-rules-performance/src/test/kotlin/dev/detekt/rules/performance/ArrayPrimitiveSpec.kt
#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::{typed_case, typed_case_ignored, typed_messages, typed_starts};

    typed_case!(is_an_array_of_primitive_type, "", r#"fun function(array: Array<Int>) {}"#, 1);
    typed_case!(is_not_an_array, "", r#"fun function(i: Int) {}"#, 0);
    typed_case!(is_a_specialized_array, "", r#"fun function(array: ByteArray) {}"#, 0);
    typed_case!(is_a_star_projected_array, "", r#"fun function(array: Array<*>) {}"#, 0);
    typed_case!(is_not_present, "", r#"fun function() {}"#, 0);
    typed_case!(is_an_array_of_a_non_primitive_type, "", r#"fun function(array: Array<String>) {}"#, 0);
    typed_case!(is_an_array_of_an_array_of_a_primitive_type, "", r#"fun function(array: Array<Array<Int>>) {}"#, 1);
    typed_case!(is_a_dictionary_with_an_array_of_a_primitive_type_as_key, "", r#"fun function(dict: java.util.Dictionary<Int, Array<Int>>) {}"#, 1);
    typed_case!(both_are_arrays_of_primitive_types, "", r#"fun function(array: Array<Int>, array2: Array<Double>) {}"#, 2);
    typed_case!(is_not_an_array_2, "", r#"fun returningFunction(): Int { return 1 }"#, 0);
    typed_case!(is_a_specialized_array_2, "", r#"fun returningFunction(): CharArray { return CharArray(0) }"#, 0);
    typed_case!(is_a_star_projected_array_2, "", r#"fun returningFunction(): Array<*> { return emptyArray<Any>() }"#, 0);
    typed_case!(is_not_explicitly_set, "", r#"fun returningFunction() {}"#, 0);
    typed_case!(is_arrayof_char, "", r#"fun foo(x: Char) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_byte, "", r#"fun foo(x: Byte) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_short, "", r#"fun foo(x: Short) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_int, "", r#"fun foo(x: Int) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_long, "", r#"fun foo(x: Long) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_float, "", r#"fun foo(x: Float) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_double, "", r#"fun foo(x: Double) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_boolean, "", r#"fun foo(x: Boolean) = arrayOf(x)"#, 1);
    typed_case!(is_arrayof_string, "", r#"fun foo(x: String) = arrayOf(x)"#, 0);
    typed_case!(is_intarrayof, "", r#"fun test(x: Int) = intArrayOf(x)"#, 0);
    // Not applicable (tests detekt's workaround for Analysis API crashes, KT-77222): does not crash when analysis throws an exception in returnsArrayPrimitive
    //             // Resolves #9362
    //             val code = "fun foo() { arrayOf(1) }"
    //             val ktFile = compileContentForTest(code)
    //             val result = subject.visitFile(
    //                 ktFile,
    //                 org.jetbrains.kotlin.config.LanguageVersionSettingsImpl.DEFAULT,
    //             )
    //             assertThat(result).isEmpty()
    //         
    // Not applicable (tests detekt's workaround for Analysis API crashes, KT-77222): does not crash when analysis throws an exception in isArrayPrimitive
    //             // Resolves #9362
    //             val code = "fun foo(x: Array<Int>) {}"
    //             val ktFile = compileContentForTest(code)
    //             val result = subject.visitFile(
    //                 ktFile,
    //                 org.jetbrains.kotlin.config.LanguageVersionSettingsImpl.DEFAULT,
    //             )
    //             assertThat(result).isEmpty()
    //         
}
