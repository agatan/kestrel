use super::*;
use crate::parse_file;

#[test]
fn navigates_function() {
    let t = parse_file("fun <T> String.foo(a: Int = 1, vararg b: T): Int = a + 1\n");
    let file = KtFile::root(&t).unwrap();
    let decl = file.declarations(&t).next().unwrap();
    let f = KtNamedFunction::cast(&t, decl.0).unwrap();
    assert_eq!(f.name(&t), Some("foo"));
    assert!(!f.has_block_body(&t));
    assert!(!f.is_local(&t));
    assert_eq!(f.receiver_type_reference(&t).unwrap().text(&t), "String");
    assert_eq!(f.type_reference(&t).unwrap().text(&t), "Int");
    let params = f.value_parameters(&t);
    assert_eq!(params.len(), 2);
    assert_eq!(params[0].default_value(&t).unwrap().text(&t), "1");
    assert!(params[1].is_var_arg(&t));
    let body = KtBinaryExpression::cast(&t, f.body_expression(&t).unwrap().0).unwrap();
    assert_eq!(body.operation_token(&t), Some(crate::kind::SyntaxKind::PLUS));
    assert_eq!(body.left(&t).unwrap().text(&t), "a");
    assert_eq!(body.right(&t).unwrap().text(&t), "1");
}

#[test]
fn navigates_class_and_calls() {
    let src = "class A(val x: Int) : B(x), C by d {\n  companion object\n  fun f() { g<Int>(1, y = 2) { it } }\n}\n";
    let t = parse_file(src);
    let file = KtFile::root(&t).unwrap();
    let c = KtClassOrObject::cast(&t, file.declarations(&t).next().unwrap().0).unwrap();
    assert_eq!(c.name(&t), Some("A"));
    assert_eq!(c.primary_constructor_parameters(&t).len(), 1);
    assert!(c.primary_constructor_parameters(&t)[0].has_val_or_var(&t));
    let entries = c.super_type_list_entries(&t);
    assert_eq!(entries.len(), 2);
    assert!(entries[0].as_call_entry(&t).is_some());
    assert_eq!(entries[1].as_delegated_entry(&t).unwrap().delegate_expression(&t).unwrap().text(&t), "d");
    let decls = c.declarations(&t);
    let comp = KtObjectDeclaration::cast(&t, decls[0].0).unwrap();
    assert!(comp.is_companion(&t));
    assert_eq!(comp.name(&t), Some("Companion"));
    let f = KtNamedFunction::cast(&t, decls[1].0).unwrap();
    let block = f.body_block_expression(&t).unwrap();
    let call = KtCallExpression::cast(&t, block.first_statement(&t).unwrap().0).unwrap();
    assert_eq!(call.callee_expression(&t).unwrap().text(&t), "g");
    let args = call.value_arguments(&t);
    assert_eq!(args.len(), 3);
    assert_eq!(args[1].argument_name(&t).unwrap().as_name(&t), Some("y"));
    assert!(args[2].is_lambda_argument(&t));
    assert!(args[2].lambda_expression(&t).is_some());
    assert_eq!(call.type_arguments(&t).len(), 1);
}

#[test]
fn locality() {
    let t = parse_file("fun f() { class L { fun m() {} }; val x = object { val y = 1 } }\nclass T { val p = 1 }\n");
    let mut locals = Vec::new();
    for n in t.descendants(NodeId::ROOT) {
        if let Some(d) = KtDeclaration::cast(&t, n) {
            if matches!(t.kind(n), crate::kind::SyntaxKind::CLASS | crate::kind::SyntaxKind::PROPERTY | crate::kind::SyntaxKind::FUN) {
                locals.push((d.name(&t).unwrap_or("?").to_string(), d.is_local(&t)));
            }
        }
    }
    assert_eq!(
        locals,
        vec![
            ("f".into(), false),
            ("L".into(), true),
            ("m".into(), true),
            ("x".into(), true),
            ("y".into(), true),
            ("T".into(), false),
            ("p".into(), false)
        ]
    );
}
