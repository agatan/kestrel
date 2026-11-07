//! Plugin emulation tests over small sources, the real kotlin-stdlib and
//! kotlinx-serialization-core from the local Gradle cache (skipped when absent).

use std::path::PathBuf;

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{known, ClassId, FqName, Name};
use ktrs_sema::render::render_type;
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, SessionId};

use super::PluginConfig;
use crate::diagnostics::Severity;
use crate::harness::{build, gradle_cache_jar, stdlib_jar, MemoryModule, MemoryProject};
use crate::session::{LanguageVersionSettings, Resolver};

const S: SessionId = SessionId(0);

fn serialization_jar() -> Option<PathBuf> {
    ["1.9.0", "1.8.1", "1.11.0", "1.6.2"].iter().find_map(|v| gradle_cache_jar("org.jetbrains.kotlinx", "kotlinx-serialization-core-jvm", v))
}

fn project(text: &str, config: &PluginConfig, with_serialization: bool) -> Option<MemoryProject> {
    let mut classpath = vec![stdlib_jar()?];
    if with_serialization {
        classpath.push(serialization_jar()?);
    }
    classpath.extend(crate::harness::jdk_image());
    let module = MemoryModule {
        name: "main".into(),
        files: vec![("test.kt".into(), text.into())],
        dependencies: vec![],
        friends: vec![],
        language: LanguageVersionSettings::default(),
    };
    Some(build(&[module], &classpath).with_plugins(0, config))
}

fn serialization() -> PluginConfig {
    PluginConfig { serialization: true, ..PluginConfig::default() }
}

fn class(r: &Resolver, fq: &str) -> ClassSymbol {
    let (package, rest) = fq.split_once('/').expect("package/Class");
    let mut id = ClassId::top_level(FqName::parse(package), Name::identifier(rest.split('.').next().unwrap()));
    for n in rest.split('.').skip(1) {
        id = id.nested(Name::identifier(n));
    }
    r.class_like(S, id).unwrap_or_else(|| panic!("class {fq} not found"))
}

/// Generated members of a source class, or the members of a generated class.
fn members(c: ClassSymbol, name: &str) -> Vec<CallableSymbol> {
    let n = Name::identifier(name);
    let own = c.data().members.get().and_then(|m| m.callables.get(&n)).map(|v| v.to_vec()).unwrap_or_default();
    let generated = c.data().generated.get().and_then(|g| g.members.callables.get(&n)).map(|v| v.to_vec()).unwrap_or_default();
    own.into_iter().chain(generated).collect()
}

fn constructors(c: ClassSymbol) -> Vec<CallableSymbol> {
    c.data().members.get().map(|m| m.constructors.to_vec()).unwrap_or_default()
}

/// `name(p: T, ...): R` with rendered types.
fn signature(f: CallableSymbol) -> String {
    let d = f.data();
    let tps: Vec<String> = d.type_parameters.iter().map(|p| p.name().to_string()).collect();
    let params: Vec<String> = d.signature.get().expect("signature").value_parameters.iter().map(|p| format!("{}: {}", p.name, render_type(p.ty))).collect();
    let tps = if tps.is_empty() || d.kind == CallableKind::Constructor { String::new() } else { format!("<{}> ", tps.join(", ")) };
    format!("{tps}{}({}): {}", d.id.name, params.join(", "), render_type(*d.return_type.get().expect("return type")))
}

fn is_plugin(origin: Origin) -> bool {
    matches!(origin, Origin::Plugin { plugin: super::keys::SERIALIZATION, .. })
}

const SOURCES: &str = r#"
package p

import kotlinx.serialization.*

@Serializable
data class A(val x: Int)

@Serializable
class Box<T>(val value: T)

@Serializable
object O

@Serializable
enum class E { X, Y }

@Serializable
class WithCompanion(val s: String) {
    companion object {
        fun other() = 1
    }
}

@Serializable(with = CustomSerializer::class)
class Custom(val s: String)

object CustomSerializer

@Serializable
abstract class Base

class Plain
"#;

#[test]
fn serialization_header_declarations() {
    let Some(p) = project(SOURCES, &serialization(), true) else { return };
    let diagnostics = p.run_header_phases();
    assert!(diagnostics.iter().all(|(d, _)| d.factory != "UNRESOLVED_REFERENCE"), "{diagnostics:?}");
    let r = &p.resolver;

    // `@Serializable data class A`: generated companion with `serializer()` and `$serializer`.
    let a = class(r, "p/A");
    assert_eq!(a.data().companion_name(), Some(known::DEFAULT_NAME_FOR_COMPANION_OBJECT));
    let companion = class(r, "p/A.Companion");
    assert!(is_plugin(companion.data().origin));
    assert!(r.is_companion(companion));
    assert_eq!(r.class_kind(companion), Some(ClassKind::Object));
    let s = members(companion, "serializer");
    assert_eq!(s.iter().map(|f| signature(*f)).collect::<Vec<_>>(), ["serializer(): kotlinx.serialization.KSerializer<p.A>"]);
    assert_eq!(s[0].data().status.get().unwrap().visibility, Visibility::Public);
    let ctors = constructors(companion);
    assert_eq!(ctors.len(), 1);
    assert_eq!(ctors[0].data().status.get().unwrap().visibility, Visibility::Private);

    let ser = class(r, "p/A.$serializer");
    assert_eq!(r.class_kind(ser), Some(ClassKind::Object));
    assert!(r.is_deprecation_level_hidden(ser));
    assert_eq!(r.supertypes(ser).iter().map(|t| render_type(*t)).collect::<Vec<_>>(), ["kotlinx.serialization.internal.GeneratedSerializer<p.A>"]);
    assert_eq!(members(ser, "serialize").iter().map(|f| signature(*f)).collect::<Vec<_>>(), ["serialize(encoder: kotlinx.serialization.encoding.Encoder, value: p.A): kotlin.Unit"]);
    assert_eq!(members(ser, "deserialize").iter().map(|f| signature(*f)).collect::<Vec<_>>(), ["deserialize(decoder: kotlinx.serialization.encoding.Decoder): p.A"]);
    assert_eq!(members(ser, "childSerializers").len(), 1);
    assert!(members(ser, "typeParametersSerializers").is_empty());
    let descriptor = members(ser, "descriptor");
    assert_eq!(descriptor.len(), 1);
    assert_eq!(descriptor[0].kind(), CallableKind::Property);
    assert_eq!(render_type(*descriptor[0].data().return_type.get().unwrap()), "kotlinx.serialization.descriptors.SerialDescriptor");
    for f in members(ser, "serialize").into_iter().chain(members(ser, "deserialize")) {
        assert_eq!(f.data().status.get().unwrap().modality, Modality::Final);
    }

    // Generic class: `serializer(typeSerial0: KSerializer<T>)`, `$serializer<T>` class.
    let box_companion = class(r, "p/Box.Companion");
    assert_eq!(
        members(box_companion, "serializer").iter().map(|f| signature(*f)).collect::<Vec<_>>(),
        ["<T> serializer(typeSerial0: kotlinx.serialization.KSerializer<T>): kotlinx.serialization.KSerializer<p.Box<T>>"]
    );
    let box_ser = class(r, "p/Box.$serializer");
    assert_eq!(r.class_kind(box_ser), Some(ClassKind::Class));
    assert_eq!(box_ser.data().type_parameters.len(), 1);
    assert_eq!(members(box_ser, "typeParametersSerializers").len(), 1);
    let mut ctors: Vec<String> = constructors(box_ser).iter().map(|c| signature(*c)).collect();
    ctors.sort();
    assert_eq!(ctors, ["<init>(): p.Box.$serializer<T>", "<init>(typeSerial0: kotlinx.serialization.KSerializer<T>): p.Box.$serializer<T>"]);

    // Object: `serializer()` on the object itself, no companion, no `$serializer`.
    let o = class(r, "p/O");
    assert_eq!(o.data().companion_name(), None);
    assert_eq!(members(o, "serializer").iter().map(|f| signature(*f)).collect::<Vec<_>>(), ["serializer(): kotlinx.serialization.KSerializer<p.O>"]);
    assert!(r.class_like(S, o.class_id().nested(Name::identifier("$serializer"))).is_none());

    // Enum: companion with `serializer()`; the runtime has the enum factories, no `$serializer`.
    let e_companion = class(r, "p/E.Companion");
    assert_eq!(members(e_companion, "serializer").iter().map(|f| signature(*f)).collect::<Vec<_>>(), ["serializer(): kotlinx.serialization.KSerializer<p.E>"]);
    assert!(r.class_like(S, class(r, "p/E").class_id().nested(Name::identifier("$serializer"))).is_none());

    // Declared companion: `serializer()` is added to it, no companion is generated.
    let wc = class(r, "p/WithCompanion");
    assert_eq!(wc.data().companion, Some(known::DEFAULT_NAME_FOR_COMPANION_OBJECT));
    assert!(wc.data().generated.get().unwrap().companion.is_none());
    let wcc = class(r, "p/WithCompanion.Companion");
    assert!(wcc.data().origin.is_source());
    assert_eq!(members(wcc, "serializer").len(), 1);
    assert_eq!(members(wcc, "other").len(), 1);

    // `@Serializable(with = ...)`: companion `serializer()`, no `$serializer`.
    assert_eq!(members(class(r, "p/Custom.Companion"), "serializer").len(), 1);
    assert!(r.class_like(S, class(r, "p/Custom").class_id().nested(Name::identifier("$serializer"))).is_none());
    assert!(class(r, "p/CustomSerializer").data().generated.get().is_none());

    // Abstract: companion only.
    assert_eq!(members(class(r, "p/Base.Companion"), "serializer").len(), 1);
    assert!(r.class_like(S, class(r, "p/Base").class_id().nested(Name::identifier("$serializer"))).is_none());

    // Not serializable.
    let plain = class(r, "p/Plain");
    assert!(plain.data().generated.get().is_none());
    assert_eq!(plain.data().companion_name(), None);
}

#[test]
fn serialization_requires_the_plugin() {
    let Some(p) = project(SOURCES, &PluginConfig::default(), true) else { return };
    p.run_header_phases();
    let a = class(&p.resolver, "p/A");
    assert_eq!(a.data().companion_name(), None);
    assert!(a.data().generated.get().is_none());
}

#[test]
fn serialization_meta_serializable_and_keep() {
    let src = r#"
package p

import kotlinx.serialization.*

@OptIn(ExperimentalSerializationApi::class)
@MetaSerializable
@Target(AnnotationTarget.CLASS)
annotation class MySerializable

@MySerializable
class M(val x: Int)

@OptIn(ExperimentalSerializationApi::class)
@KeepGeneratedSerializer
@Serializable(with = KS::class)
class K(val x: Int)

object KS
"#;
    let Some(p) = project(src, &serialization(), true) else { return };
    p.run_header_phases();
    let r = &p.resolver;
    assert_eq!(members(class(r, "p/M.Companion"), "serializer").len(), 1);
    assert!(r.class_like(S, class(r, "p/M").class_id().nested(Name::identifier("$serializer"))).is_some());
    // `@KeepGeneratedSerializer`: internal `generatedSerializer()` and a `$serializer`.
    let kc = class(r, "p/K.Companion");
    assert_eq!(members(kc, "serializer").len(), 1);
    let generated = members(kc, "generatedSerializer");
    assert_eq!(generated.len(), 1);
    assert_eq!(generated[0].data().status.get().unwrap().visibility, Visibility::Internal);
    assert!(r.class_like(S, class(r, "p/K").class_id().nested(Name::identifier("$serializer"))).is_some());
}

/// Error diagnostics of a fully resolved project.
fn resolved_errors(p: MemoryProject, text: &str) -> Vec<String> {
    let resolved = p.resolve_all();
    resolved
        .diagnostics
        .iter()
        .filter(|(d, _)| d.severity == Severity::Error)
        .map(|(d, range)| {
            let snippet = range.map(|(s, e)| &text[s as usize..e as usize]).unwrap_or("");
            format!("{} {snippet:?} {:?}", d.factory, d.args)
        })
        .collect()
}

#[test]
fn serialization_calls_resolve() {
    let src = r#"
package p

import kotlinx.serialization.*
import kotlinx.serialization.builtins.serializer

@Serializable
data class A(val x: Int)

@Serializable
class Box<T>(val value: T)

@Serializable
object O

@Serializable
enum class E { X }

@Serializable
class WithCompanion(val s: String) {
    companion object
}

fun use() {
    val a: KSerializer<A> = A.serializer()
    val b: KSerializer<Box<Int>> = Box.serializer(Int.serializer())
    val o: KSerializer<O> = O.serializer()
    val e: KSerializer<E> = E.serializer()
    val w: KSerializer<WithCompanion> = WithCompanion.serializer()
    val d = A.serializer().descriptor
}
"#;
    let Some(p) = project(src, &serialization(), true) else { return };
    let errors = resolved_errors(p, src);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn serialization_calls_unresolved_without_plugin() {
    let src = "package p\nimport kotlinx.serialization.*\n@Serializable data class A(val x: Int)\nfun use() { A.serializer() }\n";
    let Some(p) = project(src, &PluginConfig::default(), true) else { return };
    let errors = resolved_errors(p, src);
    assert!(errors.iter().any(|e| e.starts_with("UNRESOLVED_REFERENCE")), "{errors:#?}");
}

#[test]
fn all_open_status() {
    let src = r#"
package p

annotation class AllOpen

@AllOpen
annotation class Meta

@AllOpen
class C {
    fun f() {}
    val x = 1
    final fun g() {}
}

class Sub : C()

@Meta
class ViaMeta

@AllOpen
interface I

@AllOpen
object Obj

class NotAnnotated { fun h() {} }
"#;
    let config = PluginConfig { all_open_annotations: vec![FqName::parse("p.AllOpen")], ..PluginConfig::default() };
    let Some(p) = project(src, &config, false) else { return };
    let p = p.resolve_all();
    let r = p.phase.r;
    let modality = |c: ClassSymbol| c.data().status.get().expect("status").modality;
    let member = |c: ClassSymbol, n: &str| -> Modality {
        let s = c.data().members.get().unwrap().callables[&Name::identifier(n)][0];
        s.data().status.get().expect("status").modality
    };
    let c = class(r, "p/C");
    assert_eq!(modality(c), Modality::Open);
    assert_eq!(member(c, "f"), Modality::Open);
    assert_eq!(member(c, "x"), Modality::Open);
    let getter = c.data().members.get().unwrap().callables[&Name::identifier("x")][0].data().accessors.get().unwrap().getter.unwrap();
    assert_eq!(getter.data().status.get().unwrap().modality, Modality::Open);
    assert_eq!(member(c, "g"), Modality::Final);
    // Subclasses of annotated classes are open too (`AbstractSimpleClassPredicateMatchingService`).
    assert_eq!(modality(class(r, "p/Sub")), Modality::Open);
    assert_eq!(modality(class(r, "p/ViaMeta")), Modality::Open);
    assert_eq!(modality(class(r, "p/I")), Modality::Abstract);
    assert_eq!(modality(class(r, "p/Obj")), Modality::Final);
    let n = class(r, "p/NotAnnotated");
    assert_eq!(modality(n), Modality::Final);
    assert_eq!(member(n, "h"), Modality::Final);
    assert!(!class(r, "p/C").data().status.get().unwrap().has(sf::DATA));
    assert!(matches!(c.data().like, ClassLikeKind::Class(ClassKind::Class)));
    let errors: Vec<_> = p.diagnostics.iter().filter(|(d, _)| d.severity == Severity::Error).map(|(d, _)| d.factory).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn plugin_options() {
    use ktrs_project::KnownPlugin;
    let c = PluginConfig::from_project(
        &[KnownPlugin::AllOpen, KnownPlugin::NoArg, KnownPlugin::KotlinxSerialization],
        &[
            "plugin:org.jetbrains.kotlin.allopen:preset=spring".into(),
            "plugin:org.jetbrains.kotlin.allopen:annotation=com.example.Open".into(),
            "plugin:org.jetbrains.kotlin.noarg:preset=jpa".into(),
            "plugin:org.jetbrains.kotlin.noarg:invokeInitializers=true".into(),
            "plugin:org.jetbrains.kotlin.allopen:preset=unknown".into(),
            "plugin:com.example.other:x=y".into(),
        ],
    )
    .unwrap();
    assert!(c.serialization);
    assert_eq!(c.all_open_annotations.len(), 7);
    assert!(c.all_open_annotations.contains(&FqName::parse("org.springframework.stereotype.Component")));
    assert!(c.all_open_annotations.contains(&FqName::parse("com.example.Open")));
    assert_eq!(c.no_arg_annotations.len(), 6);
    // all-open options without the plugin on the classpath are not applied.
    let c = PluginConfig::from_project(&[], &["plugin:org.jetbrains.kotlin.allopen:preset=spring".into()]).unwrap();
    assert!(c.all_open_annotations.is_empty());
    assert!(PluginConfig::from_project(&[KnownPlugin::AllOpen], &["plugin:org.jetbrains.kotlin.allopen:bogus=1".into()]).is_err());
    assert!(PluginConfig::from_project(&[], &["garbage".into()]).is_err());
}
