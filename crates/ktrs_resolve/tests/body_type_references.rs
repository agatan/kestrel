//! Type references inside bodies (`is`, `as`, local declarations, type arguments).

use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule, ResolvedProject};
use ktrs_resolve::session::LanguageVersionSettings;

fn resolve(source: &str) -> ResolvedProject {
    let classpath: Vec<_> = stdlib_jar().into_iter().collect();
    let module = MemoryModule {
        name: "sample".into(),
        files: vec![("sample.kt".into(), source.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    let project = build(&[module], &classpath).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    project
}

fn assert_no_diagnostics(source: &str) {
    let project = resolve(source);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}

#[test]
fn classifier_nested_in_companion_object() {
    assert_no_diagnostics(r#"
class Tuner {
    fun direct(op: Any): Boolean = op is Op.Add
    fun inLambda(ops: List<Op>): Int = ops.fold(0) { acc, op ->
        when (op) {
            is Op.Add -> acc + op.amount
            is Op.Remove -> acc - 1
        }
    }
    companion object {
        sealed interface Op {
            data class Add(val amount: Int) : Op
            data class Remove(val id: String) : Op
        }
    }
}
"#);
}

/// The initializer of a property with an implicit type sees the primary constructor
/// parameters also when another file needs the type first.
#[test]
fn implicit_property_type_with_constructor_parameter_needed_by_other_file() {
    let classpath: Vec<_> = stdlib_jar().into_iter().collect();
    let module = MemoryModule {
        name: "sample".into(),
        files: vec![
            ("user.kt".into(), "object Concrete : Base(\"t\")\nval length = Concrete.column.length\n".into()),
            ("base.kt".into(), "abstract class Base(name: String) {\n    val column = \"fk_${name}_id\"\n}\n".into()),
        ],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    let project = build(&[module], &classpath).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics.iter().map(|(d, r)| (d.factory, &d.args, r)).collect::<Vec<_>>());
}
