//! Non-local delegates span an initializer arena and separate getter/setter arenas.
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_resolve::source_provider::DeclSymbol;
use ktrs_sema::hir::{DeclKind, ExprKind, FileId, Reference};
use ktrs_sema::types::{Projection, TypeId, TypeKind};
use ktrs_sema::typesystem::type_utils::standard_types;

fn check(property: &str, factory: &str, expected: TypeId) {
    check_with_extra(property, factory, expected, "");
}

fn check_with_extra(property: &str, factory: &str, expected: TypeId, extra: &str) {
    check_delegate(property, factory, expected, expected, extra);
}

fn check_delegate(property: &str, factory: &str, expected: TypeId, call_type: TypeId, extra: &str) {
    for member in [false, true] {
        let declaration = if member {
            format!("class Owner {{ {property} }}")
        } else {
            property.to_owned()
        };
        let source = format!(
            r#"
import kotlin.properties.*
import kotlin.reflect.KProperty
fun <T> inject(): ReadOnlyProperty<Any?, T> = TODO()
fun <T> consuming(block: (T) -> Unit): ReadOnlyProperty<Any?, T> = TODO()
fun <T> mutableInject(): ReadWriteProperty<Any?, T> = TODO()
class Provider<T> {{
    operator fun provideDelegate(r: Any?, p: KProperty<*>): ReadOnlyProperty<Any?, T> = TODO()
}}
fun <T> provider(): Provider<T> = TODO()
class GenericProvider {{
    operator fun <T> provideDelegate(r: Any?, p: KProperty<*>): ReadOnlyProperty<Any?, T> = TODO()
}}
class SetterDelegate<T> {{
    operator fun getValue(r: Any?, p: KProperty<*>): String = ""
    operator fun setValue(r: Any?, p: KProperty<*>, value: T) {{}}
}}
fun <T> setterDelegate(): SetterDelegate<T> = TODO()
{extra}
{declaration}
"#
        );
        let module = MemoryModule {
            name: "sample".into(),
            files: vec![("sample.kt".into(), source)],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        };
        let project = build(&[module], &stdlib_jar().into_iter().collect::<Vec<_>>()).resolve_all();
        assert!(
            project.internal_errors.is_empty(),
            "member={member}: {:?}",
            project.internal_errors
        );
        assert!(
            project.diagnostics.is_empty(),
            "member={member}: {:?}",
            project.diagnostics
        );
        let r = project.phase.r;
        let file = r.hir_file(FileId::new(0));
        let (session, idx) = r.file_loc(file.id);
        let symbols = &r.session(session).sources.file_symbols[idx as usize];
        let (i, p) = file
            .decls
            .iter()
            .enumerate()
            .find(|(_, d)| {
                d.name.as_str() == "value"
                    && matches!(&d.kind, DeclKind::Property(p) if p.delegate.is_some())
            })
            .expect("delegated property");
        let Some(DeclSymbol::Callable(symbol)) = symbols.decl_symbols[i] else {
            panic!("property symbol")
        };
        assert_eq!(
            symbol.data().return_type.get(),
            Some(&expected),
            "member={member}: property type"
        );
        let DeclKind::Property(p) = &p.kind else {
            unreachable!()
        };
        let delegate = p.delegate.expect("delegate");
        let body = project
            .phase
            .resolved(file.id, delegate.body)
            .expect("published initializer");
        let call = body
            .arena
            .exprs
            .iter()
            .find_map(|e| match &e.kind {
                ExprKind::Call {
                    callee: Reference::ResolvedNamed { name, .. },
                    resolved: Some(a),
                    ..
                } if name.as_str() == factory => Some(a),
                _ => None,
            })
            .expect("completed delegate call");
        assert_eq!(
            call.type_arguments.as_slice(),
            &[Projection::Invariant(call_type)],
            "member={member}: {factory} type arguments"
        );
        // Every operator arena is published with resolved calls and concrete types.
        for accessor in [p.getter, p.setter].into_iter().flatten() {
            let DeclKind::PropertyAccessor(a) = &file.decl(accessor).kind else {
                unreachable!()
            };
            let code = a.body.expect("accessor body");
            let b = project
                .phase
                .resolved(file.id, code.body)
                .expect("published accessor");
            assert!(b.arena.exprs.iter().any(|e| matches!(&e.kind, ExprKind::Call { callee: Reference::ResolvedNamed { name, .. }, .. } if matches!(name.as_str(), "getValue" | "setValue"))));
            for expr in &b.arena.exprs {
                if matches!(
                    &expr.kind,
                    ExprKind::QualifiedAccess {
                        callee: Reference::DelegateField { .. },
                        ..
                    }
                ) {
                    let ty = expr.ty.expect("delegate field type");
                    assert!(
                        !ktrs_sema::typesystem::type_utils::contains(ty, &mut |t| matches!(
                            t.kind(),
                            TypeKind::TypeVariable { .. }
                        )),
                        "member={member}: uncompleted delegate field {ty:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn inject_uses_declared_property_type() {
    check(
        "private val value: String by inject()",
        "inject",
        standard_types().string,
    );
}

#[test]
fn provide_delegate_shares_inference_with_initializer_and_getter() {
    check(
        "val value: String by provider()",
        "provider",
        standard_types().string,
    );
}

#[test]
fn generic_provide_delegate_uses_declared_property_type() {
    check(
        "val value: String by GenericProvider()",
        "provideDelegate",
        standard_types().string,
    );
}

#[test]
fn lazy_infers_property_and_delegate_type_arguments() {
    check(
        "val value by lazy { \"text\" }",
        "lazy",
        standard_types().string,
    );
}

#[test]
fn not_null_uses_declared_property_type() {
    check(
        "var value: String by Delegates.notNull()",
        "notNull",
        standard_types().string,
    );
}

#[test]
fn mutable_delegate_uses_get_value_and_set_value() {
    check(
        "var value: String by mutableInject()",
        "mutableInject",
        standard_types().string,
    );
}

#[test]
fn set_value_constrains_a_type_parameter_not_used_by_get_value() {
    check(
        "var value: String by setterDelegate()",
        "setterDelegate",
        standard_types().string,
    );
}

#[test]
fn implicitly_typed_var_resolves_setter_after_getter_inference() {
    check(
        "var value by Delegates.notNull<String>()",
        "notNull",
        standard_types().string,
    );
}

#[test]
fn implicit_delegated_types_are_published_consistently_across_files() {
    // The owner can be entered both by its own task and by callers computing implicit types.
    let mut files = vec![(
        "owner.kt".into(),
        r#"
import kotlin.properties.ReadOnlyProperty
fun <T> inject(): ReadOnlyProperty<Any?, T> = TODO()
class Owner(seed: String) {
    val text by lazy { seed }
    val explicit: String by inject()
}
val top by lazy { Owner("text").text }
"#
        .into(),
    )];
    for i in 0..8 {
        files.push((
            format!("use{i}.kt"),
            format!("val use{i} by lazy {{ top + Owner(\"\").text }}"),
        ));
    }
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files,
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &stdlib_jar().into_iter().collect::<Vec<_>>(),
    );
    let r = Box::leak(Box::new(project.resolver));
    ktrs_resolve::phases::run_header_phases_sequential(r);
    let phase = ktrs_resolve::body::pipeline::create_phase(r);
    let timings = ktrs_resolve::body::pipeline::with_big_stacks(|| {
        ktrs_resolve::body::pipeline::run(phase, true)
    });
    assert!(timings.failures.is_empty(), "{:?}", timings.failures);
    let files: Vec<_> = (0..9).map(FileId::new).collect();
    assert!(r.sink.take_sorted().is_empty());
    assert!(ktrs_resolve::body::pipeline::collect_diagnostics(phase, &files).is_empty());
    for session in &r.sessions {
        for (i, file) in session.sources.files.iter().enumerate() {
            for (d, decl) in file.decls.iter().enumerate() {
                if !matches!(&decl.kind, DeclKind::Property(p) if p.delegate.is_some()) {
                    continue;
                }
                let Some(DeclSymbol::Callable(symbol)) =
                    session.sources.file_symbols[i].decl_symbols[d]
                else {
                    panic!("property symbol")
                };
                assert_eq!(
                    symbol.data().return_type.get(),
                    Some(&standard_types().string),
                    "{}",
                    decl.name
                );
            }
        }
    }
}

#[test]
fn delegate_lambda_waits_for_get_value_constraints_before_cfg_exit() {
    check(
        "val value: String by consuming { it.length }",
        "consuming",
        standard_types().string,
    );
}

#[test]
fn identity_provide_delegate_exposes_the_scope_without_fixing_outer_variables() {
    check_with_extra(
        "val value: String by inject()",
        "inject",
        standard_types().string,
        "operator fun <K> K.provideDelegate(r: Any?, p: KProperty<*>): K = this",
    );
}

#[test]
fn delegate_lambda_with_a_type_variable_expected_type_uses_getter_constraints() {
    let string = standard_types().string;
    let function = TypeId::class(
        ktrs_sema::name::ClassId::from_string("kotlin/Function1"),
        vec![Projection::Invariant(string), Projection::Invariant(string)],
        false,
    );
    check_with_extra(
        "var value: (String) -> String by property({ it })",
        "property",
        function,
        "fun <T> property(initial: T): ReadWriteProperty<Any?, T> = TODO()",
    );
}

#[test]
fn unresolved_delegate_call_still_analyzes_its_lambda() {
    let project = build(
        &[MemoryModule {
            name: "sample".into(),
            files: vec![(
                "sample.kt".into(),
                "class Owner { val value: Int by Missing.lazy { 42 } }".into(),
            )],
            dependencies: vec![],
            friends: vec![],
            language: LanguageVersionSettings::default(),
        }],
        &stdlib_jar().into_iter().collect::<Vec<_>>(),
    )
    .resolve_all();
    assert!(
        project.internal_errors.is_empty(),
        "{:?}",
        project.internal_errors
    );
    assert!(project
        .diagnostics
        .iter()
        .any(|d| d.0.factory == "UNRESOLVED_REFERENCE"));
}

#[test]
fn delegate_factory_returning_a_type_variable_keeps_the_getter_result_type() {
    let string = standard_types().string;
    check_delegate(
        "val value by remember { State(\"text\") }", "remember", string,
        TypeId::class(ktrs_sema::name::ClassId::from_string("State"), vec![Projection::Invariant(string)], false),
        "class State<T>(val item: T)\noperator fun <T> State<T>.getValue(r: Any?, p: KProperty<*>): T = item\nfun <T> remember(block: () -> T): T = block()",
    );
}
