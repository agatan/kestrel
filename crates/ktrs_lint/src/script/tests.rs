use std::path::Path;

use crate::engine::Engine;
use crate::rules::detekt::test_util::{trim_indent, typed_classpath};
use crate::Config;

fn write_scripts(scripts: &[(&str, &str)]) -> (std::path::PathBuf, Vec<std::path::PathBuf>) {
    let dir = std::env::temp_dir().join(format!("ktrs-script-test-{}-{}", std::process::id(), scripts.iter().map(|s| s.0).collect::<Vec<_>>().join("-")));
    std::fs::create_dir_all(&dir).expect("tmp");
    let paths = scripts
        .iter()
        .map(|(name, src)| {
            let p = dir.join(name);
            std::fs::write(&p, src).expect("write");
            p
        })
        .collect();
    (dir, paths)
}

fn render(mut issues: Vec<crate::Issue>) -> Vec<String> {
    issues.sort_by_key(|i| (i.finding.start, i.finding.rule));
    issues.iter().map(|i| format!("{}:{} {} {}", i.line, i.column, i.finding.rule, i.finding.message)).collect()
}

fn lint_syntax(scripts: &[(&str, &str)], config: &str, code: &str) -> Vec<String> {
    let (_, paths) = write_scripts(scripts);
    let rules = super::load(&paths, "custom").expect("load");
    let config = Config::from_yaml_str(config).expect("config");
    let mut engine = Engine::new(&[], &config, Path::new("/project")).expect("engine");
    engine.add_custom_rules(&rules, &config).expect("rules");
    let tree = ktrs_syntax::parse_file(&trim_indent(code));
    render(engine.lint("/project/src/Test.kt", &tree))
}

fn lint_typed(scripts: &[(&str, &str)], code: &str) -> Option<Vec<String>> {
    let classpath = typed_classpath()?;
    let (_, paths) = write_scripts(scripts);
    let rules = super::load(&paths, "custom").expect("load");
    let config = Config::empty();
    let mut engine = Engine::with_type_resolution(&[], &config, Path::new("/project")).expect("engine");
    engine.add_custom_rules(&rules, &config).expect("rules");
    let module = ktrs_resolve::harness::MemoryModule {
        name: "main".into(),
        files: vec![("Test.kt".into(), trim_indent(code))],
        dependencies: vec![],
        friends: vec![],
        language: ktrs_resolve::session::LanguageVersionSettings { language_version: ktrs_sema::typesystem::LanguageVersion::KOTLIN_2_4, ..Default::default() },
    };
    let project = ktrs_resolve::harness::build(&[module], &classpath).resolve_all();
    let tree = &project.trees[0];
    let issues = ktrs_resolve::body::pipeline::with_big_stacks(|| {
        let semantic = ktrs_resolve::semantic::FileSemantic::new(project.phase, ktrs_sema::hir::FileId::new(0), tree, Vec::new());
        engine.lint_with_semantic("/project/src/Test.kt", tree, Some(&semantic))
    });
    Some(render(issues))
}

const NO_PRINTLN: &str = r#"
export default {
  id: "NoPrintln",
  description: "println is not allowed",
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const callee = node.callee;
      if (callee && callee.text === "println" && !(ctx.options.allowedIn || []).some((n) => n === enclosingFunction(node))) {
        ctx.report(node, `no println: ${node.arguments.map((a) => a.text).join(", ")}`);
      }
    },
  },
};

function enclosingFunction(node) {
  for (let p = node.parent; p; p = p.parent) if (p.kind === "FUN") return p.name;
  return null;
}
"#;

#[test]
fn syntax_rule_with_lazy_nodes_and_options() {
    let code = "fun main() {\n    println(1, 2)\n}\nfun other() {\n    println(\"x\")\n}";
    assert_eq!(lint_syntax(&[("noPrintln.js", NO_PRINTLN)], "", code), vec!["2:5 NoPrintln no println: 1, 2", "5:5 NoPrintln no println: \"x\""]);
    // Options from detekt.yml, @Suppress and rule set activation behave like built-in rules.
    assert_eq!(lint_syntax(&[("noPrintln.js", NO_PRINTLN)], "custom:\n  NoPrintln:\n    allowedIn: ['main']\n", code), vec!["5:5 NoPrintln no println: \"x\""]);
    assert!(lint_syntax(&[("noPrintln.js", NO_PRINTLN)], "custom:\n  NoPrintln:\n    active: false\n", code).is_empty());
    let suppressed = "@Suppress(\"NoPrintln\")\nfun main() {\n    println(1)\n}";
    assert!(lint_syntax(&[("noPrintln.js", NO_PRINTLN)], "", suppressed).is_empty());
}

#[test]
fn typescript_rules_are_stripped() {
    let ts = r#"
interface Ctx { report(node: unknown, message: string): void }
export default {
  id: "NoTodo",
  visit: {
    CALL_EXPRESSION(node: any, ctx: Ctx): void {
      const callee = node.callee as any;
      if (callee?.text === "TODO") ctx.report(node, "TODO left in code");
    },
  },
};
"#;
    assert_eq!(lint_syntax(&[("noTodo.ts", ts)], "", "fun f(): Int = TODO()"), vec!["1:16 NoTodo TODO left in code"]);
}

#[test]
fn load_errors_name_the_script() {
    let (_, paths) = write_scripts(&[("bad.js", "export default { id: \"Bad\", visit: { NOT_A_KIND() {} } };")]);
    let err = super::load(&paths, "custom").err().expect("error");
    assert!(err.contains("unknown node kind `NOT_A_KIND`"), "{err}");
    let (_, paths) = write_scripts(&[("syntax.js", "export default {")]);
    assert!(super::load(&paths, "custom").is_err());
}

#[test]
#[should_panic(expected = "script rule Throws")]
fn script_errors_are_not_swallowed() {
    let throws = "export default { id: \"Throws\", visit: { CALL_EXPRESSION(node, ctx) { throw new Error(\"boom\"); } } };";
    lint_syntax(&[("throws.js", throws)], "", "fun f() = g()");
}

#[test]
fn semantic_api() {
    let rule = r#"
export default {
  id: "NowWithoutClock",
  requiresTypes: true,
  visit: {
    CALL_EXPRESSION(node, ctx) {
      const call = ctx.semantic.call(node);
      if (!call || call.symbol.name !== "now" || !call.symbol.containingClass?.startsWith("java.time.")) return;
      const takesClock = call.symbol.parameters.some((p) => p.type.isSubtypeOf("java.time.Clock"));
      if (!takesClock) ctx.report(node, `${call.fqName} without a Clock returns ${call.returnType.fqName}`);
    },
    PROPERTY(node, ctx) {
      const t = ctx.semantic.declaration(node)?.returnType;
      if (t && t.platform) ctx.report(node, `platform type ${t}`);
    },
  },
};
"#;
    let code = "import java.time.Clock\nimport java.time.LocalDate as Day\nfun f(c: Clock) {\n    Day.now()\n    Day.now(c)\n    val p = System.getProperty(\"x\")\n}";
    let Some(r) = lint_typed(&[("now.js", rule)], code) else { return };
    assert_eq!(
        r,
        vec!["4:9 NowWithoutClock java.time.LocalDate.now without a Clock returns java.time.LocalDate", "6:5 NowWithoutClock platform type ft<kotlin.String, kotlin.String?>"]
    );
}

#[test]
fn scripts_listed_in_the_rules_file() {
    let (dir, _) = write_scripts(&[("noPrintln.js", NO_PRINTLN)]);
    let rules_file = dir.join("ktrs-rules.yml");
    std::fs::write(&rules_file, "ruleSet: project\nscripts: ['*.js']\nrules:\n  - id: NoTodo\n    message: todo\n    match: { pattern: TODO() }\n").expect("write");
    let rules = crate::custom::load(&rules_file).expect("load");
    let ids: Vec<(&str, &str)> = rules.iter().map(|r| (r.meta.rule_set, r.meta.id)).collect();
    assert_eq!(ids, vec![("project", "NoTodo"), ("project", "NoPrintln")]);
}
