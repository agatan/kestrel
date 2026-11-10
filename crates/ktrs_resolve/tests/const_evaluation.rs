//! Self-written regressions for compile-time constants without IntrinsicConstEvaluation (a 2.5
//! feature): comparisons, `==`/`!=`, `&&`/`||`, number conversions, `Char.code`,
//! `String.length`/`get`, `Char` arithmetic, `mod`/`floorDiv` and mixed-width arithmetic are
//! constant, `if`/`when` are not. Values and diagnostics confirmed with kotlinc 2.4.21 (`javap
//! -constants` of the compiled file class).

use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings};
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::phases::annotations::const_value;
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::name::{FqName, Name};
use ktrs_sema::hir::FileId;
use ktrs_sema::symbols::{ConstValue, SessionId};

const SOURCE: &str = r#"const val INT = 0
const val LONG = 0L
const val c1 = 1 < 2
const val c2 = INT >= 5
const val c3 = LONG <= 3L
const val c4 = 1.5 > 1
const val c5 = "a" < "b"
const val c6 = 'a' < 'b'
const val b1 = true && false
const val b2 = true || INT == 0
const val e1 = "x" == "x"
const val e2 = 1 != 2
const val ch = '\n'.code.toByte()
const val len = "abc".length
const val get = "abc"[1]
const val conv = 300.toByte()
const val dc = 3.7.toInt()
const val chp = 'a' + 1
const val chm = 'c' - 'a'
const val md = (-7).mod(3)
const val fd = (-7).floorDiv(2)
const val sh = 1L shl 3
const val bs = 1.toShort() + 2.toShort()
const val fl = 1.5f * 2
const val flag = true
const val viaIf = if (flag) "True" else "Error"
const val viaWhen = when (flag) { true -> 1; false -> 2 }
"#;

#[test]
fn builtin_operations_on_constants_are_constant() {
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), SOURCE.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    // kotlinc 2.4 (CONST_VAL_WITH_CONTROL_FLOW_IN_INITIALIZER is reported since 2.5).
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..DiagnosticSettings::default() };
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.iter().map(|(d, _)| d.clone()).collect());
    let mut errors: Vec<(String, String)> = diagnostics
        .iter()
        .filter(|d| d.factory.starts_with("CONST_VAL"))
        .map(|d| {
            let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
            (d.factory.to_string(), SOURCE[start as usize..end as usize].to_string())
        })
        .collect();
    errors.sort();
    assert_eq!(
        errors,
        vec![
            ("CONST_VAL_WITH_NON_CONST_INITIALIZER".to_string(), r#"if (flag) "True" else "Error""#.to_string()),
            ("CONST_VAL_WITH_NON_CONST_INITIALIZER".to_string(), "when (flag) { true -> 1; false -> 2 }".to_string()),
        ]
    );
    let value = |name: &str| {
        let mut out = Default::default();
        project.phase.r.top_level_callables(SessionId(0), FqName::ROOT, Name::new(name), &mut out);
        const_value(project.phase.r, out[0])
    };
    use ConstValue as C;
    let expected = [
        ("c1", C::Bool(true)),
        ("c2", C::Bool(false)),
        ("c3", C::Bool(true)),
        ("c4", C::Bool(true)),
        ("c5", C::Bool(true)),
        ("c6", C::Bool(true)),
        ("b1", C::Bool(false)),
        ("b2", C::Bool(true)),
        ("e1", C::Bool(true)),
        ("e2", C::Bool(true)),
        ("ch", C::Byte(10)),
        ("len", C::Int(3)),
        ("get", C::Char('b' as u16)),
        ("conv", C::Byte(44)),
        ("dc", C::Int(3)),
        ("chp", C::Char('b' as u16)),
        ("chm", C::Int(2)),
        ("md", C::Int(2)),
        ("fd", C::Int(-4)),
        ("sh", C::Long(8)),
        ("bs", C::Int(3)),
        ("fl", C::Float(3.0)),
    ];
    for (name, v) in expected {
        assert_eq!(value(name), Some(v), "{name}");
    }
}

#[test]
fn shadowed_stdlib_extensions_are_not_constant() {
    let source = "fun Int.mod(other: Int) = 10\nconst val a = (-5).mod(2)\nconst val b = 5.floorDiv(3)\n";
    let project = build(
        &[MemoryModule { name: "sample".into(), files: vec![("sample.kt".into(), source.into())], dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default() }],
        &[stdlib_jar().expect("kotlin-stdlib required")],
    )
    .resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    // kotlinc 2.4 (CONST_VAL_WITH_CONTROL_FLOW_IN_INITIALIZER is reported since 2.5).
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..DiagnosticSettings::default() };
    let diagnostics = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings, project.diagnostics.iter().map(|(d, _)| d.clone()).collect());
    let errors: Vec<(String, String)> = diagnostics
        .iter()
        .map(|d| {
            let (start, end) = d.range(&project.trees[0]).expect("diagnostic position");
            (d.factory.to_string(), source[start as usize..end as usize].to_string())
        })
        .collect();
    assert_eq!(errors, vec![("CONST_VAL_WITH_NON_CONST_INITIALIZER".to_string(), "(-5).mod(2)".to_string())]);
}
