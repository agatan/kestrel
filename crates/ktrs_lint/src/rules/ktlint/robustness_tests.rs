//! All ktlint rules must not panic on valid (or broken) input, in particular with non-ASCII
//! text: offsets are byte offsets into UTF-8 while ktlint works on UTF-16 strings.

use std::path::Path;

use crate::config::Config;
use crate::engine::Engine;
use crate::rules::ktlint::test_support::lint;

const SNIPPETS: &[&str] = &[
    "/**\n * [別紙―１ 診療科区分](https://example.com/x.pdf)\n * @see [医薬品・特定器材](https://example.com)\n * @param 値 説明\n */\nfun foo(値: Int) = 値\n",
    "package パッケージ.名前\n\nimport a.b.クラス\nimport a.b.`バッククォート`\n\n// コメント  です   \nclass クラス(val 名前: String, val `表示 名`: Int) {\n    fun 関数() = \"文字列 $名前 ${名前.length}\"   \n}\n",
    "val 𝔁 = listOf(\"𝔁𝔁\", '日', \"\"\"\n    日本語\n    \"\"\".trimIndent())\nval y = 𝔁 .map { 日 -> 日 }\n",
    "fun f() {\n    when (val x = \"é\") {\n        \"é\" -> /* 日本 */ 1\n        else ->\n            2\n    }\n    if (true) 1 else 2 // 日本語のコメント　全角スペース\n}\n",
    "@Suppress(\"名前\") @Deprecated(\"非推奨\")\nenum class 列挙 { ＡＢＣ, ｄｅｆ, 日本 ; }\ntypealias 型 = Map<String, List<日本>>\n",
    "class A{fun 日本(){val x=1+2;val y=listOf(1,2,);println(\"日本\")}}\n",
    "fun g(a: Int,\n      b: Int) = a+b /* 日\n本 */ + 1\n",
    "val s = \"\"\"\n  |日本 ${'$'}x\n  \"\"\".trimMargin()\n",
    "import 日本.*\nfun 長い関数名を持つ関数(引数１: String, 引数２: String, 引数３: String, 引数４: String, 引数５: String, 引数６: String) = 1\n",
    "fun broken(日本 { val = \"é\n",
];

fn all_ktlint_rules(code_style: &str) -> Engine {
    let providers = super::providers();
    let mut y = format!("ktlint:\n  code_style: '{code_style}'\n");
    for p in &providers {
        y.push_str(&format!("  {}:\n    active: true\n    maxLineLength: 30\n", p.meta.id));
    }
    let mut engine = Engine::new(&providers, &Config::from_yaml_str(&y).unwrap(), Path::new("")).unwrap();
    engine.autocorrect = true;
    engine
}

#[test]
fn all_rules_on_non_ascii_input() {
    for style in ["ktlint_official", "intellij_idea", "android_studio"] {
        let engine = all_ktlint_rules(style);
        for code in SNIPPETS {
            for (path, tree) in [("日本.kt", ktrs_syntax::parse_file(code)), ("日本.kts", ktrs_syntax::parse_script(code))] {
                for issue in engine.lint(path, &tree) {
                    assert!(code.is_char_boundary(issue.finding.start as usize), "{issue:?}");
                    for e in &issue.finding.edits {
                        assert!(code.is_char_boundary(e.start as usize) && code.is_char_boundary(e.end as usize), "{issue:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn no_unused_imports_kdoc_link_after_cjk_text() {
    let code = "import a.Used\nimport a.Unused\n\n/**\n * [別紙―１ 診療科区分](https://example.com/x.pdf) [Used]\n * @see [医薬品・特定器材](https://example.com)\n */\nfun foo() = 1\n";
    lint("NoUnusedImports", code).assert_violations(&[(2, 1, "Unused import")]);
}

#[test]
fn max_line_length_counts_utf16_units() {
    // 10 CJK chars = 10 UTF-16 units (30 bytes); `𝔁` is 2 UTF-16 units.
    lint("MaximumLineLength", "val x = \"日本日本日本日本日本\"\n").max_line_length(20).assert_no_violations();
    // On the first line the line's first leaf starts at offset 0, so ktlint reports column max + 2.
    lint("MaximumLineLength", "val x = \"𝔁𝔁𝔁𝔁𝔁𝔁\"\n").max_line_length(20).assert_violations(&[(1, 22, "Exceeded max line length (20)")]);
    lint("MaximumLineLength", "\nval x = \"日日日日日日日日日日日日\"\n").max_line_length(20).assert_violations(&[(2, 21, "Exceeded max line length (20)")]);
}

#[test]
fn trailing_spaces_after_japanese_comment() {
    lint("NoTrailingSpaces", "// 日本語  \nval x = 1\n").assert_violations(&[(1, 7, "Trailing space(s)")]);
}
