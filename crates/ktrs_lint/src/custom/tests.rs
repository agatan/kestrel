use std::path::Path;

use crate::engine::Engine;
use crate::rules::detekt::test_util::{trim_indent, typed_classpath};
use crate::Config;

/// Lints `code` with the rules of `rules_yaml` and the detekt config `config` (syntax only).
fn lint_syntax(rules_yaml: &str, config: &str, code: &str) -> Vec<String> {
    let rules = super::parse(rules_yaml).expect("rules");
    let config = Config::from_yaml_str(config).expect("config");
    let mut engine = Engine::new(&[], &config, Path::new("/project")).expect("engine");
    engine.add_custom_rules(&rules, &config).expect("rules");
    let code = trim_indent(code);
    let tree = ktrs_syntax::parse_file(&code);
    render(engine.lint("/project/src/Test.kt", &tree))
}

fn render(mut issues: Vec<crate::Issue>) -> Vec<String> {
    issues.sort_by_key(|i| (i.finding.start, i.finding.rule));
    issues.iter().map(|i| format!("{}:{} {} {}", i.line, i.column, i.finding.rule, i.finding.message)).collect()
}

/// Resolves `code` against the stdlib and the JDK and lints it with the rules (type resolution).
fn lint_typed(rules_yaml: &str, code: &str) -> Option<Vec<String>> {
    let classpath = typed_classpath()?;
    let rules = super::parse(rules_yaml).expect("rules");
    let config = Config::empty();
    let mut engine = Engine::with_type_resolution(&[], &config, Path::new("/project")).expect("engine");
    engine.add_custom_rules(&rules, &config).expect("rules");
    let code = trim_indent(code);
    let module = ktrs_resolve::harness::MemoryModule {
        name: "main".into(),
        files: vec![("Test.kt".into(), code)],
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

#[test]
fn pattern_rule_with_metavariables_in_message() {
    let rules = r#"
rules:
  - id: NoThreadSleep
    message: "Thread.sleep($MS) blocks the thread"
    match:
      pattern: Thread.sleep($MS)
"#;
    let r = lint_syntax(rules, "", "fun f() {\n    Thread.sleep(100)\n    Other.sleep(1)\n}");
    assert_eq!(r, vec!["2:5 NoThreadSleep Thread.sleep(100) blocks the thread"]);
}

#[test]
fn inside_not_and_modifiers() {
    let rules = r#"
rules:
  - id: NoSleepInSuspend
    message: blocking call in a suspend function
    match:
      pattern: Thread.sleep($$$)
      inside: { kind: FUN, modifier: suspend }
      not: { inside: { kind: LAMBDA_EXPRESSION } }
"#;
    let code = "suspend fun a() { Thread.sleep(1) }\nfun b() { Thread.sleep(1) }\nsuspend fun c() { run { Thread.sleep(1) } }";
    assert_eq!(lint_syntax(rules, "", code), vec!["1:19 NoSleepInSuspend blocking call in a suspend function"]);
}

#[test]
fn any_has_regex_and_where() {
    let rules = r#"
rules:
  - id: NoSecretLogging
    message: "do not log $MSG"
    match:
      any:
        - pattern: $LOGGER.info($MSG)
        - pattern: $LOGGER.warn($MSG)
      where:
        $LOGGER: { regex: "^log(ger)?$" }
        $MSG: { has: { kind: REFERENCE_EXPRESSION, regex: "(?i)password|token" } }
"#;
    let code = "fun f() {\n    log.info(\"x $password\")\n    log.warn(\"ok\")\n    other.info(token)\n    logger.warn(user.token)\n}";
    assert_eq!(lint_syntax(rules, "", code), vec!["2:5 NoSecretLogging do not log \"x $password\"", "5:5 NoSecretLogging do not log user.token"]);
}

#[test]
fn detekt_semantics_suppress_excludes_severity_and_config() {
    let rules = r#"
ruleSet: project
rules:
  - id: NoPrintln
    message: no println
    severity: warning
    match: { pattern: println($$$) }
  - id: NoPrintlnInTests
    message: no println in tests
    excludes: ['**/src/**']
    match: { pattern: println($$$) }
"#;
    let code = "fun f() {\n    println(1)\n}\n@Suppress(\"NoPrintln\")\nfun g() { println(2) }";
    let rules_ = super::parse(rules).expect("rules");
    let config = Config::empty();
    let mut engine = Engine::new(&[], &config, Path::new("/project")).expect("engine");
    engine.add_custom_rules(&rules_, &config).expect("rules");
    let tree = ktrs_syntax::parse_file(code);
    let issues = engine.lint("/project/src/Test.kt", &tree);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, crate::Severity::Warning);
    assert_eq!(issues[0].finding.rule_set, "project");
    // detekt.yml overrides the rule's own settings.
    assert!(lint_syntax(rules, "project:\n  NoPrintln:\n    active: false\n", code).is_empty());
    assert!(lint_syntax(rules, "project:\n  active: false\n", code).is_empty());
}

#[test]
fn rules_with_type_predicates_need_type_resolution() {
    let rules = r#"
rules:
  - id: NoNow
    message: no now
    match: { call: { callee: java.time.LocalDate.now } }
"#;
    let parsed = super::parse(rules).expect("rules");
    assert!(parsed[0].meta.requires_types);
    assert!(lint_syntax(rules, "", "fun f() = java.time.LocalDate.now()").is_empty());
}

#[test]
fn invalid_rules_are_reported() {
    let err = |y: &str| super::parse(y).err().expect("error");
    assert!(err("rules:\n  - id: A\n    message: m\n    match: { kind: NOPE }\n").contains("unknown node kind `NOPE`"));
    assert!(err("rules:\n  - id: A\n    message: m\n    match: { regex: x }\n").contains("cannot tell which nodes to visit"));
    assert!(err("rules:\n  - id: A\n    message: m\n    match: { pattern: 'f(' }\n").contains("does not parse"));
    assert!(err("rules:\n  - id: A\n    message: m\n    mtach: {}\n").contains("unknown key `mtach`"));
    assert!(err("rules:\n  - id: A\n    message: m\n    match: { kind: FUN }\n  - id: A\n    message: m\n    match: { kind: FUN }\n").contains("duplicate rule id"));
    assert!(err("rules:\n  - id: A\n    message: m\n    match: { call: { calee: x } }\n").contains("unknown call predicate `calee`"));
}

#[test]
fn resolved_callee_independent_of_spelling() {
    let rules = r#"
rules:
  - id: NoLocalDateNow
    message: "use now(clock)"
    match:
      call:
        callee: [java.time.LocalDate.now, java.time.Instant.now]
        argumentCount: 0
"#;
    let code = "import java.time.LocalDate as Day\nimport java.time.Clock\nobject X { fun now() = 1 }\nfun f(c: Clock) {\n    Day.now()\n    java.time.Instant.now()\n    Day.now(c)\n    X.now()\n}";
    let Some(r) = lint_typed(rules, code) else { return };
    assert_eq!(r, vec!["5:9 NoLocalDateNow use now(clock)", "6:23 NoLocalDateNow use now(clock)"]);
}

#[test]
fn receiver_argument_and_missing_argument_predicates() {
    let rules = r#"
rules:
  - id: SubstringOnLists
    message: "first() on $R"
    match:
      pattern: $R.first()
      call: { receiverType: { subtypeOf: kotlin.collections.List, nullable: false } }
  - id: JoinWithoutSeparator
    message: joinToString needs an explicit separator
    match:
      call: { callee: kotlin.collections.joinToString, missingArgument: separator }
  - id: RepeatWithLiteral
    message: literal count
    match:
      call:
        callee: kotlin.text.repeat
        arguments: { n: { kind: INTEGER_CONSTANT } }
"#;
    let code = "fun f(l: List<Int>, s: Set<Int>, m: List<Int>?) {\n    l.first()\n    s.first()\n    m?.first()\n    l.joinToString()\n    l.joinToString(separator = \";\")\n    \"a\".repeat(3)\n    \"a\".repeat(l.size)\n}";
    let Some(r) = lint_typed(rules, code) else { return };
    assert_eq!(
        r,
        vec![
            "2:5 SubstringOnLists first() on l",
            "5:7 JoinWithoutSeparator joinToString needs an explicit separator",
            "7:9 RepeatWithLiteral literal count",
        ]
    );
}

#[test]
fn expression_types_and_annotations() {
    let rules = r#"
rules:
  - id: PlatformTypedLocal
    message: "platform type"
    match:
      kind: PROPERTY
      has: { kind: CALL_EXPRESSION, type: { platform: true } }
  - id: DeprecatedUse
    message: "uses a deprecated function"
    match:
      kind: CALL_EXPRESSION
      annotatedWith: kotlin.Deprecated
"#;
    let code = "@Deprecated(\"old\") fun old() = 1\nfun f() {\n    val p = System.getProperty(\"x\")\n    val q: String = \"\"\n    old()\n}";
    let Some(r) = lint_typed(rules, code) else { return };
    assert_eq!(r, vec!["3:5 PlatformTypedLocal platform type", "5:5 DeprecatedUse uses a deprecated function"]);
}

const EXAMPLE_RULES: &str = include_str!("../../../../docs/examples/ktrs-rules.yml");

#[test]
fn example_no_nullable_to_string() {
    let code = "fun f(a: Any?, s: String, n: Int?) {\n    a.toString()\n    s.toString()\n    n?.toString()\n    n.toString()\n}";
    let Some(r) = lint_typed(EXAMPLE_RULES, code) else { return };
    assert_eq!(
        r,
        vec![
            "2:5 NoNullableToString a can be null and Any?.toString() renders it as \"null\"; handle null explicitly",
            "5:5 NoNullableToString n can be null and Any?.toString() renders it as \"null\"; handle null explicitly",
        ]
    );
}

#[test]
fn example_no_transaction_in_repository() {
    // Stand-in for Exposed's `transaction` (same FQ name; the test classpath has no Exposed).
    let code = r#"
        package org.jetbrains.exposed.v1.jdbc.transactions

        fun <T> transaction(statement: () -> T): T = statement()

        class UserRepository {
            fun save() = transaction { 1 }
            fun nested() = listOf(1).map { transaction { it } }
        }
        object AuditRepository {
            fun log() = transaction { 2 }
        }
        class UserService {
            fun register() = transaction { 3 }
        }
        fun topLevel() = transaction { 4 }
    "#;
    let Some(r) = lint_typed(EXAMPLE_RULES, code) else { return };
    let message = "Do not open an Exposed transaction in a repository; let the caller own the transaction";
    assert_eq!(
        r,
        vec![
            format!("6:18 NoTransactionInRepository {message}"),
            format!("7:36 NoTransactionInRepository {message}"),
            format!("10:17 NoTransactionInRepository {message}"),
        ]
    );
}

#[test]
fn name_matcher_needs_no_types() {
    let rules = "rules:\n  - id: RepoSuffix\n    message: m\n    match: { kind: CLASS, name: 'Repository$' }\n";
    let r = lint_syntax(rules, "", "class UserRepository\nclass RepositoryFactory\nclass Other");
    assert_eq!(r, vec!["1:1 RepoSuffix m"]);
}
