use super::kdoc::KDoc;
use ktrs_syntax::kind::SyntaxKind::DOC_COMMENT;

#[test]
fn kotlin_tag_content_test_data() {
    let dir = "/private/tmp/claude-501/-Users-agatan-repos-src-github-com-agatan-ktrs/6b86509f-b1ac-4c8b-b14a-b2dcd44ff2b0/scratchpad/kdocdata";
    let mut failed = 0;
    let mut total = 0;
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.to_str().unwrap().to_owned();
        if !name.ends_with(".tagContent.txt") {
            continue;
        }
        let kt = name.replace(".tagContent.txt", ".kt");
        let code = std::fs::read_to_string(&kt).unwrap();
        let expected = std::fs::read_to_string(&name).unwrap();
        let tree = ktrs_syntax::parse_file(&code);
        let mut out = String::new();
        for (i, n) in tree.nodes().iter().enumerate() {
            if n.kind != DOC_COMMENT {
                continue;
            }
            let k = KDoc::of(&tree, ktrs_syntax::NodeId(i as u32));
            for s in k.sections() {
                for t in s.tags() {
                    out.push_str(&format!("ORIGINAL KDOC:\n{}\nCONTENT:\n{}\n\n", t.text(), t.content()));
                }
                let (a, b) = s.range();
                out.push_str(&format!("ORIGINAL KDOC:\n{}\nCONTENT:\n{}\n\n", &code[a as usize..b as usize], s.content()));
            }
        }
        total += 1;
        let norm = |s: &str| s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim_end().to_owned();
        if norm(&out) != norm(&expected) {
            failed += 1;
            std::fs::write(format!("{name}.actual"), &out).unwrap();
            eprintln!("MISMATCH {kt}");
        }
    }
    eprintln!("{failed}/{total} failed");
    assert_eq!(failed, 0);
}
