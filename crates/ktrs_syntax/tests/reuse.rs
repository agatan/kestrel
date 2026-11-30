//! A parser that reuses its buffers and recycled trees builds the same trees as a fresh one.

use ktrs_syntax::parsing::{parse, Entry};
use ktrs_syntax::{SyntaxParser, SyntaxTree};

fn dump(t: &SyntaxTree) -> String {
    let mut s = t.debug_dump("A.kt");
    for (n, m) in t.errors() {
        s.push_str(&format!("error {} {m}\n", n.0));
    }
    s
}

fn samples() -> Vec<(String, Entry)> {
    // A block of more than 65535 nodes: parents and subtree ends in the side tables.
    let mut huge = String::from("class A {\n  fun f() {\n");
    for i in 0..40_000 {
        huge.push_str(&format!("    g({i})\n"));
    }
    huge.push_str("  }\n}\n");
    vec![
        (huge, Entry::File),
        ("package a\n\nfun f() = 1\n".to_owned(), Entry::File),
        // Syntax errors, string templates (lexer state stack), receiver types inside lazily
        // reparsed bodies (truncated builders), safe calls and elvis (joined tokens).
        ("fun f( { val s = \"a${b + \"${c}\"}\" ; class }\nfun String.g() { fun Int.h() = { fun Long.k() {} } }\nval x = a?.b ?: c!!\n".to_owned(), Entry::File),
        ("plugins { id(\"x\") }\nval y by lazy { 1 }\nprintln(y)\n".to_owned(), Entry::Script),
        ("class B : C by d, E { init { when (x) { is Int -> 1; else -> } } }\n".to_owned(), Entry::File),
        (String::new(), Entry::File),
    ]
}

#[test]
fn reused_parser_builds_the_trees_of_fresh_parses() {
    let samples = samples();
    let expected: Vec<String> = samples.iter().map(|(t, e)| dump(&parse(t, *e))).collect();
    let handle = std::thread::Builder::new()
        .stack_size(64 << 20)
        .spawn(move || {
            let mut parser = SyntaxParser::new();
            // Twice over, so every sample is parsed after both larger and smaller ones.
            for round in 0..2 {
                for (i, (text, entry)) in samples.iter().enumerate() {
                    let tree = match (entry, round) {
                        (Entry::File, 0) => parser.parse_file(text.as_str()),
                        (Entry::File, _) => parser.parse_file(text.clone()),
                        (Entry::Script, _) => parser.parse_script(text.as_str()),
                    };
                    assert_eq!(tree.text(), text);
                    assert_eq!(dump(&tree), expected[i], "sample {i}, round {round}");
                    parser.recycle(tree);
                }
            }
            for (i, (text, entry)) in samples.iter().enumerate() {
                let tree = match entry {
                    Entry::File => ktrs_syntax::parse_file(text),
                    Entry::Script => ktrs_syntax::parse_script(text),
                };
                assert_eq!(dump(&tree), expected[i], "thread parser, sample {i}");
                ktrs_syntax::recycle(tree);
                let tree = match entry {
                    Entry::File => ktrs_syntax::parse_file_owned(text.clone()),
                    Entry::Script => ktrs_syntax::parse_script_owned(text.clone()),
                };
                assert_eq!(dump(&tree), expected[i], "thread parser, owned text, sample {i}");
            }
        })
        .expect("spawn");
    handle.join().expect("reuse test thread");
}

struct ParsesOnDrop;

impl Drop for ParsesOnDrop {
    fn drop(&mut self) {
        let tree = ktrs_syntax::parse_file("fun f() = 1\n");
        assert_eq!(tree.text(), "fun f() = 1\n");
        ktrs_syntax::recycle(tree);
    }
}

thread_local! {
    static GUARD: ParsesOnDrop = const { ParsesOnDrop };
}

/// Parsing from the destructor of a thread-local that outlives the thread's parser (destructors
/// run in reverse order of registration) uses a fresh parser instead of panicking.
#[test]
fn parse_from_thread_local_destructor() {
    std::thread::spawn(|| {
        GUARD.with(|_| {});
        ktrs_syntax::recycle(ktrs_syntax::parse_file("class A\n"));
    })
    .join()
    .expect("thread with a parsing destructor");
}
