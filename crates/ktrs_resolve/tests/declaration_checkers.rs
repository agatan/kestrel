//! Self-written declaration regressions; positions and messages verified with probe.sh 2.4.21.
use ktrs_resolve::checkers::{check_files, factory::DiagnosticSettings, messages};
use ktrs_resolve::diagnostics::Severity;
use ktrs_resolve::harness::{build, jdk_image, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::FileId;

fn errors(source: &str) -> Vec<(usize, usize, String)> {
    let project = build(&[MemoryModule {
        name: "sample".into(), files: vec![("sample.kt".into(), source.into())],
        dependencies: vec![], friends: vec![], language: LanguageVersionSettings::default(),
    }], &[stdlib_jar().expect("stdlib"), jdk_image().expect("JDK")]).resolve_all();
    assert!(project.internal_errors.is_empty(), "{:?}", project.internal_errors);
    let settings = DiagnosticSettings { compiler_version: Some((2, 4, 21)), ..Default::default() };
    let mut errors: Vec<_> = check_files(project.phase, &|f| &project.trees[f.idx()], &[FileId::new(0)], &|_| &settings,
        project.diagnostics.into_iter().map(|(d, _)| d).collect()).into_iter()
        .filter(|d| d.severity == Severity::Error).filter_map(|d| {
            let start = d.range(&project.trees[0])?.0 as usize;
            let line_start = source[..start].rfind('\n').map_or(0, |p| p + 1);
            Some((source[..start].matches('\n').count() + 1, start - line_start + 1, messages::render_or_raw(d.factory, &d.args)))
        }).collect();
    errors.sort();
    errors
}

#[test]
fn explicit_supertypes_and_constructor_calls() {
    let source = "class Closed\nclass ExtendsClosed : Closed()\nopen class Base\nclass MissingCall : Base\ninterface Contract\nclass Duplicate : Contract, Contract\nopen class Other\nclass Two : Base(), Other()\ninterface Bad : Base()\nclass Nullable : Contract?\nclass Delegate(val base: Base) : Base by base\n";
    let e = |l, c, m: &str| (l, c, m.to_owned());
    assert_eq!(errors(source), vec![
        e(2, 23, "This type is final, so it cannot be extended."),
        e(4, 21, "This type has a constructor, so it must be initialized here."),
        e(6, 29, "A supertype appears twice."),
        e(8, 21, "Only one class can appear in a supertype list."),
        e(9, 17, "An interface cannot extend a class."),
        e(9, 17, "Interfaces cannot initialize supertypes."),
        e(10, 26, "Supertypes cannot be nullable."),
        e(11, 34, "Delegation is supported only for interfaces."),
        e(11, 34, "This type has a constructor, so it must be initialized here."),
    ]);
}

#[test]
fn valid_declaration_lookalikes() {
    assert_eq!(errors(include_str!("everyday/classes_inheritance/valid/declaration_forms.kt")), vec![]);
}

#[test]
fn function_and_parameter_contracts() {
    let source = r#"class Concrete {
    abstract fun missing(): Int
    fun noBody(): Int
}
abstract class Abstract {
    abstract fun body(): Int = 1
    abstract fun valid(): Int
}
interface Private { private fun missing(): Int }
fun missing(): Int
infix fun top(value: Int) {}
class Parameters {
    fun many(vararg first: Int, vararg second: String) {}
    fun missingType(value) {}
    fun forbidden(vararg values: Nothing) {}
    fun property(val value: Int) {}
    constructor(var other: String)
}
fun defaults(first: Int = second, second: Int = second) {}
"#;
    assert_eq!(errors(source), vec![
        (2, 5, "Abstract function 'missing' in non-abstract class 'Concrete'.".to_owned()),
        (3, 5, "Function 'noBody' without a body must be abstract.".to_owned()),
        (6, 5, "Function 'body' with a body cannot be abstract.".to_owned()),
        (9, 21, "Function 'missing' without a body cannot be private.".to_owned()),
        (10, 1, "Function 'missing' must have a body.".to_owned()),
        (11, 1, "'infix' modifier is inapplicable to this function.".to_owned()),
        (13, 14, "Multiple vararg parameters are prohibited.".to_owned()),
        (13, 33, "Multiple vararg parameters are prohibited.".to_owned()),
        (14, 21, "An explicit type is required on a value parameter.".to_owned()),
        (15, 19, "Prohibited vararg parameter type 'Nothing'.".to_owned()),
        (16, 18, "'val' on function parameter is prohibited.".to_owned()),
        (17, 17, "'var' on secondary constructor parameter is prohibited.".to_owned()),
        (19, 27, "Parameter 'second' is uninitialized here.".to_owned()),
        (19, 49, "Parameter 'second' is uninitialized here.".to_owned()),
    ]);
}

#[test]
fn class_kind_contracts() {
    let source = r#"data class Empty()
data class NotProperty(value: Int)
data class Varargs(vararg val values: Int)
object Singleton { constructor(value: Int) }
interface HasConstructor { constructor(value: Int) }
class Companions { companion object First; companion object Second }
fun local() { object Local; interface Contract }
class Outer { inner class Inner { class Nested; interface Contract; companion object } }
open class Parent
enum class BadEnum : Parent() { A }
object Generic<T>
"#;
    assert_eq!(errors(source), vec![
        (1, 17, "Data class must have at least one primary constructor parameter.".to_owned()),
        (2, 24, "Primary constructor of data class must only have property ('val' / 'var') parameters.".to_owned()),
        (3, 20, "Primary constructor vararg parameters are prohibited for data classes.".to_owned()),
        (4, 20, "Objects cannot have constructors.".to_owned()),
        (5, 28, "Interfaces cannot have constructors.".to_owned()),
        (6, 44, "Only one companion object is allowed per class.".to_owned()),
        (7, 15, "Named object 'Local' cannot be local. Try to use an anonymous object instead.".to_owned()),
        (7, 29, "Interface 'Contract' cannot be local. Try to use an anonymous object or abstract class instead.".to_owned()),
        (8, 35, "'Class' is prohibited here.".to_owned()),
        (8, 49, "'Interface' is prohibited here.".to_owned()),
        (8, 79, "'Companion object' is prohibited here.".to_owned()),
        (10, 22, "Enum classes cannot extend classes.".to_owned()),
        (11, 15, "Type parameters are prohibited for objects.".to_owned()),
    ]);
}

#[test]
fn valid_functions_parameters_and_class_kinds() {
    for source in [
        include_str!("everyday/calls_arguments/valid/declaration_parameters.kt"),
        include_str!("everyday/class_kinds/valid/declaration_data_and_enum.kt"),
        include_str!("everyday/classes_inheritance/valid/declaration_abstract_members.kt"),
    ] { assert_eq!(errors(source), vec![]); }
}

#[test]
fn annotation_declaration_contracts() {
    let source = r#"annotation class Invalid(val values: List<String>)
annotation class Nullable(val text: String?)
annotation class Missing(text: String)
annotation class Mutable(var number: Int)
annotation class Members { fun illegal(): Int = 1; val extra: Int get() = 1 }
annotation class Projected(val values: Array<out String>)
annotation class Direct(val self: Direct)
annotation class Tag
@Tag @Tag class Repeated
@Retention(AnnotationRetention.BINARY)
@Target(AnnotationTarget.EXPRESSION)
annotation class ExpressionTag
"#;
    assert_eq!(errors(source), vec![
        (1, 38, "Invalid type of annotation member.".to_owned()),
        (2, 37, "Annotation parameters cannot be nullable.".to_owned()),
        (3, 26, "'val' keyword is missing in annotation parameter.".to_owned()),
        (4, 26, "An annotation parameter cannot be 'var'.".to_owned()),
        (5, 28, "Members are prohibited in annotation classes.".to_owned()),
        (5, 52, "Members are prohibited in annotation classes.".to_owned()),
        (6, 40, "Projection in type of annotation member.".to_owned()),
        (7, 25, "Cycle formed by one or more annotations and their parameter types.".to_owned()),
        (9, 6, "This annotation is not repeatable.".to_owned()),
        (10, 1, "Expression annotations with retention other than SOURCE are prohibited.".to_owned()),
    ]);
}

#[test]
fn property_accessor_contracts() {
    let source = r#"class Accessors {
    val readOnly: Int = 1
        set(value) {}
    val restricted: Int = 1
        private get
    var wrongSetter: Int = 1
        set(value: String) {}
    val wrongGetter: Int
        get(): String = "a"
    internal var visible: Int = 1
        public set
}
abstract class AbstractAccessors {
    abstract var restricted: Int
        private set
    abstract val body: Int
        get() = 1
}
open class OpenAccessors {
    open var value: Int = 1
        private set
}
"#;
    assert_eq!(errors(source), vec![
        (3, 9, "A 'val' property cannot have a setter.".to_owned()),
        (5, 9, "Getter visibility must be the same as property visibility.".to_owned()),
        (7, 20, "Setter parameter type must be equal to the type of the property, i.e. 'Int'.".to_owned()),
        (9, 16, "Getter return type must be equal to the type of the property, i.e. 'Int'.".to_owned()),
        (11, 9, "Setter visibility cannot be more permissive than property visibility.".to_owned()),
        (15, 9, "Private setters for abstract properties are prohibited.".to_owned()),
        (17, 9, "Property with getter implementation cannot be abstract.".to_owned()),
        (21, 9, "Private setters for open properties are prohibited.".to_owned()),
    ]);
}

#[test]
fn valid_annotations_and_accessors() {
    assert_eq!(errors(include_str!("everyday/annotations/valid/declaration_annotation_types.kt")), vec![]);
    assert_eq!(errors(include_str!("everyday/annotations/valid/declaration_annotation_arrays.kt")), vec![]);
    assert_eq!(errors(include_str!("everyday/annotations/valid/declaration_annotation_targets.kt")), vec![]);
    assert_eq!(errors(include_str!("everyday/properties/valid/declaration_accessors.kt")), vec![]);
}
