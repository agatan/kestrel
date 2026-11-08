//! Member scope and STATUS tests over small Kotlin sources and the real kotlin-stdlib (tests
//! skip when the jar is not in the local Gradle cache).
//!
//! Header phases are filled by a minimal test-only resolver ([`resolve_headers`]) that handles
//! simple user types (type parameters, classes of the file, `kotlin.*`,
//! `kotlin.collections.*`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use smallvec::SmallVec;

use ktrs_jvm::{ClasspathOptions, RootCache};
use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, DeclRef, FileId, HirFile, Modality, TypeProjectionRef, TypeRefId, TypeRefKind, Visibility};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, Origin, SessionId, Signature, Status, SyntheticKind, ValueParam};
use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeContext, TypeEnv};
use ktrs_sema::types::{Args, Projection, TypeId, TypeParamId};

use crate::library::{BuiltinsProvider, JvmLibraryProvider, LibraryOptions};
use crate::providers::SymbolProvider;
use crate::source_provider::{DeclSymbol, SourceProvider};
use crate::status_phase::{StatusPhase, StatusSession};

use super::copy_type::CallableCopyTypeCalculator;
use super::*;

// ----------------------------------------------------------------------------- environment

struct TestEnv {
    sources: SourceProvider,
    library: Option<(JvmLibraryProvider, BuiltinsProvider)>,
    cache: CorrespondingSupertypesCache,
}

const SESSION: SessionId = SessionId(7);

impl TestEnv {
    fn class(&self, id: ClassId) -> Option<ClassSymbol> {
        self.sources.class_like(id).or_else(|| {
            let (l, b) = self.library.as_ref()?;
            l.class_like(id).or_else(|| b.class_like(id))
        })
    }
}

/// Status of a source class before STATUS (declared modifiers, FIR defaults).
fn provisional_status(env: &TestEnv, c: ClassSymbol) -> Status {
    if let Some(s) = c.data().status.get() {
        return *s;
    }
    let d = source_decl(env, c.data().origin).expect("source class");
    let interface = matches!(&d.kind, DeclKind::Class(k) if k.class_kind == ClassKind::Interface);
    let modality = modality_of_modifiers(d.modifiers).unwrap_or(if interface { Modality::Abstract } else { Modality::Final });
    Status { visibility: visibility_of_modifiers(d.modifiers).unwrap_or(Visibility::Public), modality, flags: 0 }
}

impl TypeEnv for TestEnv {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        let c = self.class(class)?;
        Some(ClassInfo { like: c.data().like, status: provisional_status(self, c) })
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.class(class).map(|c| &c.data().type_parameters[..]).unwrap_or(&[])
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        let c = self.class(class)?;
        if c.data().like == ClassLikeKind::TypeAlias {
            return Some(Box::leak(Box::new([*c.data().alias_expansion.get()?])));
        }
        c.data().supertypes.get().map(|s| &s[..])
    }
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        let c = self.class(ty.class_id()?)?;
        if c.data().like != ClassLikeKind::TypeAlias {
            return None;
        }
        let expansion = *c.data().alias_expansion.get()?;
        let map: SmallVec<[(TypeParamId, TypeId); 4]> =
            c.data().type_parameters.iter().zip(ty.type_arguments()).filter_map(|(p, a)| a.type_or_none().map(|t| (*p, t))).collect();
        let ctx = TypeContext::new(self);
        let e = match ConeSubstitutorByMap::create(map, false) {
            Some(s) => s.substitute_or_self(ctx, expansion),
            None => expansion,
        };
        let e = if ty.is_marked_nullable() { e.with_marked_nullable(true) } else { e };
        Some(self.expand_type_alias(e).unwrap_or(e))
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        param.bounds()
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        feature.is_enabled_by_default(LanguageVersion::KOTLIN_2_5)
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.cache
    }
}

impl ScopeEnv for TestEnv {
    fn session_id(&self) -> SessionId {
        SESSION
    }
    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.class(id)
    }
    fn hir_file(&self, session: SessionId, file: FileId) -> Option<&HirFile> {
        assert_eq!(session, SESSION);
        self.sources.files.iter().find(|f| f.id == file).map(|f| &**f)
    }
    fn language_version(&self) -> LanguageVersion {
        LanguageVersion::KOTLIN_2_5
    }
}

fn stdlib() -> Option<PathBuf> {
    let dir = Path::new(&std::env::var_os("HOME")?).join(".gradle/caches/modules-2/files-2.1/org.jetbrains.kotlin/kotlin-stdlib/2.3.21");
    std::fs::read_dir(dir).ok()?.flatten().map(|h| h.path().join("kotlin-stdlib-2.3.21.jar")).find(|p| p.exists())
}

/// A session over `sources` and kotlin-stdlib; `None` (test skipped) without the jar.
fn session(sources: &[&str]) -> Option<(&'static TestEnv, &'static ScopeSession)> {
    let Some(jar) = stdlib() else {
        eprintln!("skip: kotlin-stdlib 2.3.21 is not in the gradle cache");
        return None;
    };
    let cache = RootCache::new(ClasspathOptions::default());
    let cp = Arc::new(cache.classpath([jar]));
    let options = LibraryOptions::default();
    let library = (JvmLibraryProvider::new(cp.clone(), options, None), BuiltinsProvider::new(cp, None, options));
    static NEXT_FILE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(10_000);
    let files = sources
        .iter()
        .map(|s| {
            let id = FileId::new(NEXT_FILE.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            Arc::new(ktrs_hir_builder::build_file(&ktrs_syntax::parse_file(s), id))
        })
        .collect();
    let env: &'static TestEnv = Box::leak(Box::new(TestEnv { sources: SourceProvider::new(SESSION, files), library: Some(library), cache: CorrespondingSupertypesCache::new() }));
    resolve_headers(env);
    let ss = ScopeSession::new(env);
    let phase = StatusPhase::new([(SESSION, StatusSession { scope_session: ss, sources: &env.sources })]);
    for f in &env.sources.files {
        phase.resolve_file(SESSION, f.id);
    }
    Some((env, ss))
}

// ----------------------------------------------------------------------------- mini header resolver

struct Resolve<'a> {
    env: &'a TestEnv,
    hir: &'a HirFile,
    syms: &'a crate::source_provider::FileSymbols,
}

impl Resolve<'_> {
    fn tp(&self, d: DeclId) -> TypeParamId {
        match self.syms.get(d) {
            Some(DeclSymbol::TypeParameter(p)) => p,
            other => panic!("type parameter {d:?}: {other:?}"),
        }
    }

    fn class_type(&self, id: ClassId, args: Args, nullable: bool) -> TypeId {
        TypeId::class(id, args, nullable)
    }

    fn resolve(&self, tr: TypeRefId, tps: &[TypeParamId], ctx_class: Option<ClassId>) -> Option<TypeId> {
        let any_nullable = standard_types().nullable_any;
        Some(match &self.hir.type_ref(tr).kind {
            TypeRefKind::Implicit => return None,
            TypeRefKind::ImplicitBuiltin(c) => self.class_type(*c, Args::new(), false),
            TypeRefKind::ImplicitNullableAny => any_nullable,
            TypeRefKind::Resolved(t) => *t,
            TypeRefKind::TypeParameter(DeclRef::File(d) | DeclRef::Local(d)) => TypeId::type_parameter(self.tp(*d), false),
            TypeRefKind::Generated { class, args } => {
                let args: Args = args.iter().map(|a| Projection::Invariant(self.resolve(*a, tps, ctx_class).expect("explicit"))).collect();
                self.class_type(*class, args, false)
            }
            TypeRefKind::User { qualifier, nullable } => {
                if qualifier.len() == 1 {
                    if let Some(p) = tps.iter().find(|p| p.name() == qualifier[0].name) {
                        return Some(TypeId::type_parameter(*p, *nullable));
                    }
                }
                let relative = FqName::from_segments(qualifier.iter().map(|q| q.name));
                let mut candidates: Vec<ClassId> = Vec::new();
                let mut c = ctx_class;
                while let Some(cc) = c {
                    candidates.push(ClassId::new(cc.package(), cc.relative().concat(relative), false));
                    c = cc.outer();
                }
                for pkg in [self.hir.package, FqName::parse("kotlin"), FqName::parse("kotlin.collections")] {
                    candidates.push(ClassId::new(pkg, relative, false));
                }
                let id = candidates.into_iter().find(|c| self.env.class(*c).is_some()).unwrap_or_else(|| panic!("unresolved type {relative:?}"));
                let args: Args = qualifier
                    .last()
                    .expect("non-empty")
                    .type_arguments
                    .iter()
                    .map(|a| match a {
                        TypeProjectionRef::Star(_) => Projection::Star,
                        TypeProjectionRef::Invariant(t, _) => Projection::Invariant(self.resolve(*t, tps, ctx_class).expect("explicit")),
                        TypeProjectionRef::In(t, _) => Projection::In(self.resolve(*t, tps, ctx_class).expect("explicit")),
                        TypeProjectionRef::Out(t, _) => Projection::Out(self.resolve(*t, tps, ctx_class).expect("explicit")),
                        TypeProjectionRef::Placeholder(_) => panic!("placeholder"),
                    })
                    .collect();
                self.class_type(id, args, *nullable)
            }
            k => panic!("test resolver: unsupported type ref {k:?}"),
        })
    }

    fn params(&self, ids: &[DeclId], tps: &[TypeParamId], ctx: Option<ClassId>) -> SmallVec<[ValueParam; 2]> {
        ids.iter()
            .map(|p| {
                let d = self.hir.decl(*p);
                let DeclKind::ValueParameter(v) = &d.kind else { panic!("value parameter") };
                let t = self.resolve(v.type_ref, tps, ctx).expect("parameter type");
                let (ty, vararg_element) = if v.is_vararg {
                    (TypeId::class(ktrs_sema::class_id!("kotlin/Array"), smallvec::smallvec![Projection::Out(t)], false), Some(t))
                } else {
                    (t, None)
                };
                ValueParam { name: d.name, ty, vararg_element, has_default: v.default_value.is_some(), is_crossinline: false, is_noinline: false, symbol: None }
            })
            .collect()
    }

    fn bounds(&self, own: &[DeclId], tps: &[TypeParamId], ctx: Option<ClassId>) {
        for d in own {
            let DeclKind::TypeParameter(t) = &self.hir.decl(*d).kind else { panic!("type parameter") };
            let b: Box<[TypeId]> = if t.bounds.is_empty() {
                Box::new([standard_types().nullable_any])
            } else {
                t.bounds.iter().map(|b| self.resolve(*b, tps, ctx).expect("bound")).collect()
            };
            self.tp(*d).data().bounds.set(b).expect("bounds once");
        }
    }

    fn callable(&self, s: CallableSymbol, d: DeclId) {
        let decl = self.hir.decl(d);
        let class = s.data().dispatch_class;
        let mut tps: Vec<TypeParamId> = s.data().type_parameters.to_vec();
        if let Some(c) = class.and_then(|c| self.env.class(c)) {
            tps.extend(c.data().type_parameters.iter().copied());
        }
        let sig = |receiver: Option<TypeId>, ctxp: &[DeclId], vps: &[DeclId]| Signature {
            receiver,
            context_parameters: self.params(ctxp, &tps, class).into_iter().collect(),
            value_parameters: self.params(vps, &tps, class),
        };
        match &decl.kind {
            DeclKind::Function(f) => {
                self.bounds(&f.type_parameters, &tps, class);
                let receiver = f.receiver.as_ref().map(|r| self.resolve(r.type_ref, &tps, class).expect("receiver"));
                s.data().signature.set(sig(receiver, &f.context_parameters, &f.value_parameters)).expect("once");
                if let Some(t) = self.resolve(f.return_type, &tps, class) {
                    s.data().return_type.set(t).expect("once");
                }
            }
            DeclKind::Constructor(c) => {
                s.data().signature.set(sig(None, &c.context_parameters, &c.value_parameters)).expect("once");
                s.data().return_type.set(self.resolve(c.return_type, &tps, class).expect("constructor type")).expect("once");
            }
            DeclKind::EnumEntry { return_type, .. } => {
                s.data().signature.set(Signature::default()).expect("once");
                s.data().return_type.set(self.resolve(*return_type, &tps, class).expect("entry type")).expect("once");
            }
            DeclKind::Property(p) => {
                self.bounds(&p.type_parameters, &tps, class);
                let receiver = p.receiver.as_ref().map(|r| self.resolve(r.type_ref, &tps, class).expect("receiver"));
                s.data().signature.set(sig(receiver, &p.context_parameters, &[])).expect("once");
                let t = self.resolve(p.return_type, &tps, class);
                if let Some(t) = t {
                    s.data().return_type.set(t).expect("once");
                }
                let a = s.data().accessors.get().copied().unwrap_or_default();
                if let Some(g) = a.getter {
                    g.data().signature.set(Signature::default()).expect("once");
                    if let Some(t) = t {
                        g.data().return_type.set(t).expect("once");
                    }
                }
                if let (Some(st), Some(t)) = (a.setter, t) {
                    st.data().return_type.set(standard_types().unit).expect("once");
                    let vp = ValueParam { name: Name::identifier("value"), ty: t, vararg_element: None, has_default: false, is_crossinline: false, is_noinline: false, symbol: None };
                    st.data().signature.set(Signature { value_parameters: smallvec::smallvec![vp], ..Default::default() }).expect("once");
                }
                if let (Some(f), Some(t)) = (a.backing_field, t) {
                    f.data().signature.set(Signature::default()).expect("once");
                    f.data().return_type.set(t).expect("once");
                }
            }
            DeclKind::PropertyAccessor(_) | DeclKind::BackingField { .. } | DeclKind::ValueParameter(_) => {}
            k => panic!("callable {k:?}"),
        }
    }
}

/// SUPERTYPES + TYPES for simple sources.
fn resolve_headers(env: &TestEnv) {
    for (hir, syms) in env.sources.files.iter().zip(&env.sources.file_symbols) {
        let r = Resolve { env, hir, syms };
        for (i, s) in syms.decl_symbols.iter().enumerate() {
            let d = DeclId::new(i as u32);
            match s {
                Some(DeclSymbol::Class(c)) => {
                    let tps = &c.data().type_parameters;
                    match &hir.decl(d).kind {
                        DeclKind::Class(k) => {
                            r.bounds(&k.type_parameters, tps, Some(c.class_id()));
                            let st: Box<[TypeId]> = k.super_types.iter().map(|t| r.resolve(*t, tps, Some(c.class_id())).expect("supertype")).collect();
                            c.data().supertypes.set(st).expect("once");
                        }
                        DeclKind::TypeAlias { type_parameters, expanded, .. } => {
                            r.bounds(type_parameters, tps, None);
                            c.data().alias_expansion.set(r.resolve(*expanded, tps, None).expect("expansion")).expect("once");
                        }
                        k => panic!("class {k:?}"),
                    }
                }
                Some(DeclSymbol::Callable(s)) => r.callable(*s, d),
                _ => {}
            }
        }
    }
}

// ----------------------------------------------------------------------------- helpers

fn cid(s: &str) -> ClassId {
    ClassId::from_string(s)
}

fn functions(scope: &dyn TypeScope, name: &str) -> Vec<CallableSymbol> {
    let mut v = Vec::new();
    scope.process_functions_by_name(Name::new(name), &mut |s| v.push(s));
    v
}

fn properties(scope: &dyn TypeScope, name: &str) -> Vec<CallableSymbol> {
    let mut v = Vec::new();
    scope.process_properties_by_name(Name::new(name), &mut |s| v.push(s));
    v
}

fn single(v: Vec<CallableSymbol>) -> CallableSymbol {
    assert_eq!(v.len(), 1, "{:?}", v.iter().map(|s| s.data().id).collect::<Vec<_>>());
    v[0]
}

fn st(s: CallableSymbol) -> Status {
    *s.data().status.get().unwrap_or_else(|| panic!("{:?} unresolved", s.data().id))
}

fn all_overridden(scope: ScopeRef, s: CallableSymbol) -> Vec<CallableSymbol> {
    let mut v = Vec::new();
    process_all_overridden(scope, OverriddenKind::of(s).unwrap(), s, &mut |o| {
        v.push(o);
        ProcessorAction::Next
    });
    v
}

fn source_class(env: &TestEnv, name: &str) -> ClassSymbol {
    env.class(ClassId::top_level(FqName::ROOT, Name::new(name))).unwrap_or_else(|| panic!("no class {name}"))
}

fn member(c: ClassSymbol, name: &str) -> CallableSymbol {
    single(c.data().members.get().unwrap().callables.get(&Name::new(name)).cloned().unwrap_or_default().to_vec())
}

fn string_type() -> TypeId {
    standard_types().string
}

// ----------------------------------------------------------------------------- library tests

#[test]
fn list_of_string_substitutes_e() {
    let Some((_, ss)) = session(&[]) else { return };
    let list_string = TypeId::class(cid("kotlin/collections/List"), smallvec::smallvec![Projection::Invariant(string_type())], false);
    let scope = ss.type_scope(list_string, CallableCopyTypeCalculator::DoNothing).expect("List scope");
    let get = single(functions(scope, "get"));
    assert_eq!(get.data().origin, Origin::Synthetic { session: SESSION, kind: SyntheticKind::SubstitutionOverrideCallSite });
    assert_eq!(*get.data().return_type.get().unwrap(), string_type());
    assert_eq!(get.data().dispatch_receiver_type, Some(list_string));
    let original = get.data().original.unwrap();
    assert_eq!(original.data().id.class, Some(cid("kotlin/collections/List")));
    // Fake overrides are created once.
    assert_eq!(single(functions(scope, "get")), get);
    let again = ss.type_scope(list_string, CallableCopyTypeCalculator::DoNothing).unwrap();
    assert_eq!(scope_addr(again), scope_addr(scope));
    assert_eq!(get_direct_overridden(scope, get, false), vec![original]);
    // `size` does not mention `E`: the dispatch receiver changes, so it is still copied.
    let size = single(properties(scope, "size"));
    assert!(is_substitution_override(size));
    assert_eq!(*size.data().return_type.get().unwrap(), standard_types().int);
    // `toString` comes from `Any` (its dispatch receiver does not mention `E`): no copy.
    let to_string = single(functions(scope, "toString"));
    assert_eq!(to_string.data().id.class, Some(cid("kotlin/Any")));
}

#[test]
fn mutable_list_add_and_overridden_chain() {
    let Some((_, ss)) = session(&[]) else { return };
    let t = TypeId::class(cid("kotlin/collections/MutableList"), smallvec::smallvec![Projection::Invariant(string_type())], false);
    let scope = ss.type_scope(t, CallableCopyTypeCalculator::DoNothing).unwrap();
    let adds = functions(scope, "add");
    assert_eq!(adds.len(), 2);
    let add = adds.iter().copied().find(|a| a.data().signature.get().unwrap().value_parameters.len() == 1).unwrap();
    assert_eq!(add.data().signature.get().unwrap().value_parameters[0].ty, string_type());
    let chain: Vec<ClassId> = all_overridden(scope, add).iter().filter_map(|s| s.data().id.class).collect();
    assert!(chain.contains(&cid("kotlin/collections/MutableList")), "{chain:?}");
    assert!(chain.contains(&cid("kotlin/collections/MutableCollection")), "{chain:?}");
}

#[test]
fn abstract_list_overrides_and_intersections() {
    let Some((env, ss)) = session(&[]) else { return };
    let abstract_list = env.class(cid("kotlin/collections/AbstractList")).unwrap();
    let scope = ss.unsubstituted_scope(abstract_list);
    // Declared `iterator` overrides both AbstractCollection's and List's.
    let iterator = single(functions(scope, "iterator"));
    assert_eq!(iterator.data().id.class, Some(cid("kotlin/collections/AbstractList")));
    let direct: Vec<ClassId> = get_direct_overridden(scope, iterator, true).iter().filter_map(|s| s.data().id.class).collect();
    assert!(direct.contains(&cid("kotlin/collections/AbstractCollection")) && direct.contains(&cid("kotlin/collections/List")), "{direct:?}");
    let all: Vec<ClassId> = all_overridden(scope, iterator).iter().filter_map(|s| unwrap_fake_overrides(*s).data().id.class).collect();
    assert!(all.contains(&cid("kotlin/collections/Collection")) && all.contains(&cid("kotlin/collections/Iterable")), "{all:?}");
    // `isEmpty` is open in AbstractCollection and abstract in List: an intersection override
    // in the class, open (the implementation subsumes nothing but is not abstract).
    let is_empty = single(functions(scope, "isEmpty"));
    assert!(is_intersection_override(is_empty), "{:?}", is_empty.data().origin);
    assert_eq!(is_empty.data().intersections.len(), 2);
    assert_eq!(st(is_empty).modality, Modality::Open);
    assert_eq!(single(functions(scope, "isEmpty")), is_empty, "intersection overrides are created once");
    // `size` is redeclared `abstract override` in AbstractList.
    let size = single(properties(scope, "size"));
    assert_eq!(size.data().id.class, Some(cid("kotlin/collections/AbstractList")));
    assert_eq!(st(size).modality, Modality::Abstract);
}

#[test]
fn type_parameter_scope_uses_bounds() {
    let Some((env, ss)) = session(&["fun <T : CharSequence> f(t: T) {}"]) else { return };
    let f = single(env.sources.file_symbols[0].decl_symbols.iter().filter_map(|s| match s {
        Some(DeclSymbol::Callable(c)) if c.kind() == CallableKind::Function => Some(*c),
        _ => None,
    }).collect());
    let t = f.data().type_parameters[0];
    let scope = ss.type_scope(TypeId::type_parameter(t, false), CallableCopyTypeCalculator::DoNothing).unwrap();
    let length = single(properties(scope, "length"));
    assert_eq!(length.data().id.class, Some(cid("kotlin/CharSequence")));
}

// ----------------------------------------------------------------------------- source tests

const HIERARCHY: &str = r#"
interface A { fun foo(): Any; val p: Int }
interface B { fun foo(): String; fun bar(x: Int) {} }
abstract class C : A, B
open class Base<T> { open fun get(t: T): T = t; protected open fun prot() {}; internal open var v: T? = null }
class Derived : Base<String>() {
    override fun get(t: String): String = t
    override fun prot() {}
}
"#;

#[test]
fn class_intersection_override_from_two_interfaces() {
    let Some((env, ss)) = session(&[HIERARCHY]) else { return };
    let c = source_class(env, "C");
    let scope = ss.unsubstituted_scope(c);
    let foo = single(functions(scope, "foo"));
    assert!(is_intersection_override(foo));
    assert_eq!(foo.data().id.class, Some(c.class_id()));
    // The most specific member (returning String) is the key.
    assert_eq!(foo.data().original.unwrap().data().id.class, Some(cid("B")));
    assert_eq!(st(foo).modality, Modality::Abstract);
    let direct: Vec<ClassId> = get_direct_overridden(scope, foo, true).iter().filter_map(|s| s.data().id.class).collect();
    assert_eq!(direct.len(), 2, "{direct:?}");
    // `bar` exists in B only: no intersection.
    let bar = single(functions(scope, "bar"));
    assert_eq!(bar.data().id.class, Some(cid("B")));
}

#[test]
fn intersection_type_scope_intersects_return_types() {
    let Some((env, ss)) = session(&[HIERARCHY]) else { return };
    let a = TypeId::class(source_class(env, "A").class_id(), Args::new(), false);
    let b = TypeId::class(source_class(env, "B").class_id(), Args::new(), false);
    let ab = type_context(env).intersect_types(&[a, b]);
    let scope = ss.type_scope(ab, CallableCopyTypeCalculator::DoNothing).unwrap();
    // `String` is more specific than `Any`: a single member, no intersection override.
    let foo = single(functions(scope, "foo"));
    assert_eq!(foo.data().id.class, Some(cid("B")));
}

#[test]
fn supertype_substitution_and_override_statuses() {
    let Some((env, ss)) = session(&[HIERARCHY]) else { return };
    let derived = source_class(env, "Derived");
    let scope = ss.unsubstituted_scope(derived);
    let get = single(functions(scope, "get"));
    assert_eq!(get, member(derived, "get"));
    // `override` without modifiers: open, and the visibility of the overridden member.
    assert_eq!(st(get).modality, Modality::Open);
    assert_eq!(st(get).visibility, Visibility::Public);
    assert_eq!(st(member(derived, "prot")).visibility, Visibility::Protected);
    let overridden = get_direct_overridden(scope, get, false);
    let o = single(overridden);
    assert!(is_substitution_override(o));
    assert_eq!(o.data().signature.get().unwrap().value_parameters[0].ty, string_type());
    assert_eq!(unwrap_substitution_overrides(o), member(source_class(env, "Base"), "get"));
    // Inherited `v` is substituted: `String?`.
    let v = single(properties(scope, "v"));
    assert_eq!(*v.data().return_type.get().unwrap(), string_type().with_marked_nullable(true));
    assert_eq!(st(v).visibility, Visibility::Internal);
    let setter = v.data().accessors.get().unwrap().setter.unwrap();
    assert_eq!(setter.data().signature.get().unwrap().value_parameters[0].ty, string_type().with_marked_nullable(true));
}

#[test]
fn status_defaults() {
    let src = r#"
interface I {
    fun abstractFun()
    fun openFun() {}
    private fun privateFun() {}
    val abstractProp: Int
    var withSetter: Int get() = 1; set(value) {}
}
open class O {
    open fun f() {}
    fun g() {}
    var v: Int = 0
        private set
    operator fun plus(o: O): O = o
    const val c = 1
    lateinit var l: String
}
class P : O() { override fun f() {}; fun plus(o: O): O = o }
sealed class S { class X : S() }
enum class E { A, B; fun h() {} }
data class D(val x: Int)
expect class Ex { fun e() }
"#;
    let Some((env, _)) = session(&[src]) else { return };
    let i = source_class(env, "I");
    assert_eq!(i.data().status.get().unwrap().modality, Modality::Abstract);
    assert_eq!(st(member(i, "abstractFun")).modality, Modality::Abstract);
    assert_eq!(st(member(i, "openFun")).modality, Modality::Open);
    assert_eq!(st(member(i, "privateFun")).modality, Modality::Final);
    assert_eq!(st(member(i, "abstractProp")).modality, Modality::Abstract);
    assert_eq!(st(member(i, "withSetter")).modality, Modality::Open);

    let o = source_class(env, "O");
    assert_eq!(o.data().status.get().unwrap().modality, Modality::Open);
    assert_eq!(st(member(o, "f")).modality, Modality::Open);
    assert_eq!(st(member(o, "g")), Status { visibility: Visibility::Public, modality: Modality::Final, flags: sf::HAS_STABLE_PARAMETER_NAMES });
    let v = member(o, "v");
    let a = v.data().accessors.get().unwrap();
    assert_eq!(st(a.getter.unwrap()).visibility, Visibility::Public);
    assert_eq!(st(a.setter.unwrap()).visibility, Visibility::Private);
    assert!(st(v).has(sf::IS_VAR));
    assert!(st(member(o, "c")).has(sf::CONST));
    assert!(st(member(o, "l")).has(sf::LATEINIT));

    let p = source_class(env, "P");
    assert_eq!(st(member(p, "f")).modality, Modality::Open);
    assert!(st(member(p, "f")).has(sf::OVERRIDE));
    // `operator` is inherited from the overridden `plus`... only for overrides: `P.plus` does
    // not override (`O.plus` is final and P's `plus` is not `override`), so it is not inherited.
    assert!(st(member(o, "plus")).has(sf::OPERATOR));

    let s = source_class(env, "S");
    let s_ctor = s.data().members.get().unwrap().constructors[0];
    assert_eq!(st(s_ctor).visibility, Visibility::Protected);
    assert!(st(s_ctor).has(sf::FROM_SEALED));
    let e = source_class(env, "E");
    let e_ctor = e.data().members.get().unwrap().constructors[0];
    assert_eq!(st(e_ctor).visibility, Visibility::Private);
    assert!(st(e_ctor).has(sf::FROM_ENUM));
    assert!(st(member(e, "A")).has(sf::STATIC));
    let values = member(e, "values");
    assert!(st(values).has(sf::STATIC));

    let d = source_class(env, "D");
    assert!(d.data().status.get().unwrap().has(sf::DATA));
    assert_eq!(st(member(d, "copy")).visibility, Visibility::Public);
    assert_eq!(st(member(d, "component1")).visibility, Visibility::Public);

    let ex = source_class(env, "Ex");
    assert!(st(member(ex, "e")).has(sf::EXPECT));
}

#[test]
fn data_class_synthesized_members_and_static_scope() {
    let src = "data class D(val x: Int)\nenum class E { A }";
    let Some((env, ss)) = session(&[src]) else { return };
    let d = source_class(env, "D");
    let scope = ss.unsubstituted_scope(d);
    let equals = single(functions(scope, "equals"));
    assert_eq!(equals.data().origin, Origin::Synthetic { session: SESSION, kind: SyntheticKind::DataClassMember });
    assert!(st(equals).has(sf::OPERATOR));
    let direct = get_direct_overridden(scope, equals, false);
    assert_eq!(single(direct).data().id.class, Some(cid("kotlin/Any")));
    assert_eq!(single(functions(scope, "hashCode")).data().id.class, Some(d.class_id()));
    assert_eq!(single(functions(scope, "component1")).data().id.class, Some(d.class_id()));

    let e = source_class(env, "E");
    let statics = ss.static_callable_member_scope(e).expect("enum statics");
    let mut entries = Vec::new();
    statics.process_properties_by_name(Name::new("A"), &mut |s| entries.push(s));
    assert_eq!(entries.len(), 1);
    // Enum entries are static: not in the use-site scope.
    assert!(properties(ss.unsubstituted_scope(e), "A").is_empty());
    assert!(ss.static_callable_member_scope(d).is_none());
}

#[test]
fn delegated_members() {
    let src = r#"
interface I { fun foo(): Int; val p: String; fun bar() {} }
class Impl : I { override fun foo() = 1; override val p = "" }
class D(i: I) : I by i { override fun bar() {} }
"#;
    let Some((env, ss)) = session(&[src]) else { return };
    let d = source_class(env, "D");
    let scope = ss.unsubstituted_scope(d);
    let foo = single(functions(scope, "foo"));
    assert!(is_delegated(foo));
    assert_eq!(foo.data().id.class, Some(d.class_id()));
    assert_eq!(st(foo).modality, Modality::Open);
    assert_eq!(*foo.data().return_type.get().unwrap(), standard_types().int);
    let p = single(properties(scope, "p"));
    assert!(is_delegated(p));
    assert_eq!(single(get_direct_overridden(scope, foo, false)).data().id.class, Some(cid("I")));
    // Declared `bar` wins over delegation.
    assert_eq!(single(functions(scope, "bar")), member(d, "bar"));
}

#[test]
fn implicit_return_types_are_deferred() {
    let src = r#"
open class G<T> { open fun id(t: T) = t }
class H : G<String>()
"#;
    let Some((env, ss)) = session(&[src]) else { return };
    let h = source_class(env, "H");
    let id = single(functions(ss.unsubstituted_scope(h), "id"));
    assert!(id.data().return_type.get().is_none());
    // The base type is still implicit: nothing to compute yet.
    assert_eq!(CallableCopyTypeCalculator::CalculateDeferredWhenPossible.compute_return_type(env, id), None);
    let g_id = member(source_class(env, "G"), "id");
    let t = g_id.data().dispatch_class.and_then(|c| env.class(c)).unwrap().data().type_parameters[0];
    g_id.data().return_type.set(TypeId::type_parameter(t, false)).unwrap();
    assert_eq!(CallableCopyTypeCalculator::CalculateDeferredWhenPossible.compute_return_type(env, id), Some(string_type()));
    assert_eq!(*id.data().return_type.get().unwrap(), string_type());
}

#[test]
fn source_class_implementing_library_list() {
    let src = r#"
abstract class MyList : List<String> {
    override fun get(index: Int): String = ""
}
"#;
    let Some((env, ss)) = session(&[src]) else { return };
    let c = source_class(env, "MyList");
    let scope = ss.unsubstituted_scope(c);
    let get = single(functions(scope, "get"));
    assert_eq!(get, member(c, "get"));
    let o = single(get_direct_overridden(scope, get, false));
    assert!(is_substitution_override(o));
    assert_eq!(unwrap_substitution_overrides(o).data().id.class, Some(cid("kotlin/collections/List")));
    let contains = single(functions(scope, "contains"));
    assert_eq!(contains.data().signature.get().unwrap().value_parameters[0].ty, string_type());
    assert_eq!(contains.data().origin, Origin::Synthetic { session: SESSION, kind: SyntheticKind::FakeOverride });
}
