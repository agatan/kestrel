//! Deeply nested inputs must parse (on a thread with a large stack) and stay lossless.

fn parse_on_big_stack(src: String) {
    std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let tree = ktrs_syntax::parse_file(&src);
            assert_eq!(tree.node_text(ktrs_syntax::NodeId::ROOT), src);
        })
        .unwrap()
        .join()
        .unwrap();
}

const N: usize = 2000;

#[test]
fn deep_lambdas_and_ifs() {
    parse_on_big_stack(format!("fun f() = {}1{}", "foo(a, { x -> if (x) {\n".repeat(N), "} })\n".repeat(N)));
}

#[test]
fn deep_parentheses_and_templates() {
    parse_on_big_stack(format!("val x = {}1{}", "(".repeat(N), ")".repeat(N)));
    parse_on_big_stack(format!("val s = {}1{}", "\"${".repeat(N), "}\"".repeat(N)));
}

#[test]
fn unclosed_nesting() {
    parse_on_big_stack(format!("fun f() {{\n{}", "foo({ x ->\n".repeat(N)));
}

#[test]
fn long_chains() {
    parse_on_big_stack(format!("val x = {}", vec!["a"; 50_000].join(" + ")));
    parse_on_big_stack(format!("val x = a{}", ".b(1)".repeat(20_000)));
}
