//! Port of compiler/fir/fir-jvm/src/org/jetbrains/kotlin/fir/java/{FirJavaFacade.kt,
//! JavaSymbolProvider.kt, JavaUtils.kt (modality, class kind), declarations/FirJavaClass.kt,
//! declarations/FirJavaTypeParameter.kt (bounds states)} and the enum member generation of
//! compiler/fir/tree/src/org/jetbrains/kotlin/fir/EnumClassUtils.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust.
//!
//! # Laziness and publication
//!
//! FIR builds a `FirJavaClass` without touching other classes and computes annotations, type
//! parameter bounds, supertypes and declarations lazily. Here a class symbol is allocated
//! without lookups ([`JavaFacade::class_symbol`] → `build`), then its *header* is completed before
//! the symbol is returned: annotations, enhanced type parameter bounds and enhanced supertypes
//! (`complete_header`). Header computations look up other classes, which may come back to a
//! class whose header is in progress on the same thread; such recursive requests get the symbol
//! as it is, and the type environment ([`super::session::JavaAwareEnv`]) serves the first-round
//! bounds and the unenhanced supertypes of headers in progress, the states upstream's lazy
//! properties expose. Another thread meeting an incomplete header completes it itself and the
//! first publication wins (`OnceLock::set`), so threads never wait on each other.
//! Meta-annotation lookup uses [`JavaFacade::class_annotations`] to publish annotations
//! independently of the annotation class's header. Defaults and unenhanced supertypes also
//! compute before publication: annotation class literals retain FIR's raw-bound erasure,
//! which can recursively request other headers.
//!
//! Declarations (`FirLazyJavaDeclarationList`) are built on demand by [`ensure_members`] and
//! published to `ClassData::members`; they carry unenhanced (flexible) types. Their enhancement
//! belongs to the use-site member scope (see `enhancement::signature`).
//!
//! # Deviations
//!
//! - `JavaVisibilities.ProtectedStaticVisibility` has no `Visibility` of its own and is
//!   represented as `ProtectedAndPackage`.
//! - Effective visibility is not computed (no field in `Status`).
//! - Value parameter symbols of Java members are not allocated (`ValueParam::symbol` is `None`).

use std::cell::RefCell;
use std::sync::{Arc, LazyLock, OnceLock};

use parking_lot::{Mutex, RwLock};
use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_java::model::{
    is_object_method_in_interface, JavaClass, JavaClassOrigin, JavaModifiers, JavaType, JavaTypeParameter, JavaTypeParameterRef, JavaVisibility,
    TypeParameterOwner,
};
use ktrs_java::JavaModelSession;
use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{known, CallableId, ClassId, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{
    status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassData, ClassLikeKind, ClassMembers, ClassSymbol, ConstValue, Origin,
    PropertyAccessors, SessionId, Signature, Status, TypeParamData, TypeParamOwner, ValueParam,
};
use ktrs_sema::types::{Args, Projection, TypeId, TypeKind, TypeParamId, Variance};

use super::annotations::{constant, convert_annotations, has_metadata_annotation};
use super::class_map::java_to_kotlin_class_map;
use super::enhancement::signature;
use super::session::JavaSession;
use super::type_conversion::{any_flexible, ConversionMode, JavaTypeConverter, TypeParameterStack};

/// Which session the classes of a facade belong to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FacadeKind {
    /// Class files of a library session (`FirDeclarationOrigin.Java.Library`).
    Library,
    /// Java sources of a source session (`FirDeclarationOrigin.Java.Source`).
    Source(SessionId),
}

/// `FirJavaFacade` + the class cache of `JavaSymbolProvider`.
pub struct JavaFacade {
    model: JavaModelSession,
    kind: FacadeKind,
    session: OnceLock<&'static dyn JavaSession>,
    classes: RwLock<FxHashMap<ClassId, Option<ClassSymbol>>>,
    errors: Mutex<Vec<String>>,
}

/// Java-specific data of a Java class symbol (the `FirJavaClass` fields `ClassData` has no field
/// for).
pub struct JavaClassInfo {
    pub facade: &'static JavaFacade,
    pub java: Arc<JavaClass>,
    pub outer: Option<ClassSymbol>,
    /// The class's own type parameters (`ClassData::type_parameters` adds the outer class's for
    /// inner classes).
    pub own_type_parameters: Box<[TypeParamId]>,
    /// `classJavaTypeParameterStack`.
    pub stack: TypeParameterStack<'static>,
    /// `isJavaNonAbstractSealed`.
    pub is_non_abstract_sealed: bool,
    first_round_bounds: OnceLock<Box<[Box<[TypeId]>]>>,
    unenhanced_supertypes: OnceLock<Box<[TypeId]>>,
    /// `contextQualifiers` (`extractDefaultQualifiers(owner)`).
    pub(crate) default_qualifiers: OnceLock<Option<super::enhancement::qualifiers::JavaTypeQualifiersByElementType>>,
}

/// What a Java member symbol was built from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JavaMemberKind {
    /// `JavaClass::methods[i]`.
    Method(usize),
    /// `JavaClass::fields[i]` (fields and enum entries).
    Field(usize),
    /// `JavaClass::constructors[i]`.
    Constructor(usize),
    /// The implicit default constructor.
    DefaultConstructor,
    /// The constructor of an annotation class (parameters from its methods).
    AnnotationConstructor,
    /// The canonical constructor of a source record without one.
    RecordConstructor,
    /// The accessor of `JavaClass::record_components[i]` (source records).
    RecordComponentAccessor(usize),
    EnumValues,
    EnumValueOf,
    EnumEntries,
}

/// Java-specific data of a declared (unenhanced) Java member.
pub struct JavaMemberInfo {
    pub class: ClassSymbol,
    pub kind: JavaMemberKind,
    /// The member's type parameter stack (its own on top of the class's).
    pub stack: &'static TypeParameterStack<'static>,
    /// `FirConstructor.isPrimary`.
    pub is_primary: bool,
    /// `isJavaRecordComponent`.
    pub is_java_record_component: bool,
}

/// Side tables keyed by symbol (process-wide, like the symbol arenas).
struct SideTable<K, V: 'static> {
    shards: Box<[RwLock<FxHashMap<K, &'static V>>]>,
}

impl<K: std::hash::Hash + Eq + Copy, V> SideTable<K, V> {
    fn new() -> Self {
        SideTable {
            shards: (0..32).map(|_| RwLock::new(FxHashMap::default())).collect(),
        }
    }
    fn shard(&self, k: &K) -> &RwLock<FxHashMap<K, &'static V>> {
        use std::hash::BuildHasher;
        &self.shards[(rustc_hash::FxBuildHasher.hash_one(k) >> 40) as usize % 32]
    }
    fn get(&self, k: &K) -> Option<&'static V> {
        self.shard(k).read().get(k).copied()
    }
    fn insert(&self, k: K, v: V) -> &'static V {
        let v: &'static V = Box::leak(Box::new(v));
        self.shard(&k).write().insert(k, v);
        v
    }
}

static CLASS_INFOS: LazyLock<SideTable<ClassSymbol, JavaClassInfo>> = LazyLock::new(SideTable::new);
static MEMBER_INFOS: LazyLock<SideTable<CallableSymbol, JavaMemberInfo>> = LazyLock::new(SideTable::new);

thread_local! {
    /// Java class headers being completed on this thread.
    static HEADERS_IN_PROGRESS: RefCell<Vec<ClassSymbol>> = const { RefCell::new(Vec::new()) };
    static MEMBERS_IN_PROGRESS: RefCell<Vec<ClassSymbol>> = const { RefCell::new(Vec::new()) };
}

fn in_progress(stack: &'static std::thread::LocalKey<RefCell<Vec<ClassSymbol>>>, sym: ClassSymbol) -> bool {
    stack.with(|s| s.borrow().contains(&sym))
}

/// Runs `f` with `sym` marked in progress; `None` when it already is (a recursive request).
fn guarded<R>(stack: &'static std::thread::LocalKey<RefCell<Vec<ClassSymbol>>>, sym: ClassSymbol, f: impl FnOnce() -> R) -> Option<R> {
    if in_progress(stack, sym) {
        return None;
    }
    stack.with(|s| s.borrow_mut().push(sym));
    struct Pop(&'static std::thread::LocalKey<RefCell<Vec<ClassSymbol>>>);
    impl Drop for Pop {
        fn drop(&mut self) {
            self.0.with(|s| s.borrow_mut().pop());
        }
    }
    let _pop = Pop(stack);
    Some(f())
}

/// The Java data of a Java class symbol.
pub fn java_class_info(sym: ClassSymbol) -> Option<&'static JavaClassInfo> {
    CLASS_INFOS.get(&sym)
}

/// The Java data of a declared Java member.
pub fn java_member_info(sym: CallableSymbol) -> Option<&'static JavaMemberInfo> {
    MEMBER_INFOS.get(&sym)
}

/// Registers `copy` (a renamed or re-typed copy of a declared Java method, `buildJavaMethodCopy`)
/// as built from the same Java declaration as `original`.
pub(crate) fn copy_member_info(original: CallableSymbol, copy: CallableSymbol) {
    if let Some(i) = java_member_info(original) {
        MEMBER_INFOS.insert(
            copy,
            JavaMemberInfo {
                class: i.class,
                kind: i.kind,
                stack: i.stack,
                is_primary: i.is_primary,
                is_java_record_component: i.is_java_record_component,
            },
        );
    }
}

impl JavaFacade {
    /// Creates a facade over a Java model session; it lives for the whole process. The session
    /// is bound later ([`JavaFacade::bind`]) because it usually contains the facade's provider.
    pub fn new(model: JavaModelSession, kind: FacadeKind) -> &'static JavaFacade {
        Box::leak(Box::new(JavaFacade {
            model,
            kind,
            session: OnceLock::new(),
            classes: RwLock::new(FxHashMap::default()),
            errors: Mutex::new(Vec::new()),
        }))
    }

    pub fn bind(&self, session: &'static dyn JavaSession) {
        if self.session.set(session).is_err() {
            panic!("Java facade bound twice");
        }
    }

    pub fn session(&self) -> &'static dyn JavaSession {
        *self.session.get().expect("Java facade used before its session was bound")
    }

    pub fn kind(&self) -> FacadeKind {
        self.kind
    }

    pub fn model(&self) -> &JavaModelSession {
        &self.model
    }

    /// Errors met while building Java models (the lookups that hit them found nothing).
    pub fn errors(&self) -> Vec<String> {
        self.errors.lock().clone()
    }

    pub(crate) fn report(&self, what: String) {
        self.errors.lock().push(what);
    }

    /// The Java model of a class (`JavaClassFinder.findClass`), built without loading symbols.
    pub fn model_class(&self, id: ClassId) -> Option<Arc<JavaClass>> {
        match self.model.find_class(id) {
            Ok(c) => c,
            Err(e) => {
                self.report(format!("{}: {e}", id.as_string()));
                None
            }
        }
    }

    /// `JavaSymbolProvider.getClassLikeSymbolByClassId`: the class symbol with its header
    /// complete (or in progress on this thread).
    pub fn class_symbol(&'static self, id: ClassId) -> Option<ClassSymbol> {
        let sym = self.get_or_build(id)?;
        complete_header(sym);
        Some(sym)
    }

    /// Raw declaration annotations, independent of bounds, supertypes and enhancement.
    pub fn class_annotations(
        &'static self,
        id: ClassId,
    ) -> Option<&'static [ktrs_sema::symbols::AnnotationValue]> {
        let sym = self.get_or_build(id)?;
        Some(declaration_annotations(
            sym,
            java_class_info(sym).expect("Java class"),
        ))
    }

    fn get_or_build(&'static self, id: ClassId) -> Option<ClassSymbol> {
        if id.is_local() {
            return None;
        }
        if let Some(r) = self.classes.read().get(&id) {
            return *r;
        }
        let built = self.build(id);
        *self.classes.write().entry(id).or_insert(built)
    }

    /// `convertJavaClassToFir`: allocation only, no lookups of other classes.
    fn build(&'static self, id: ClassId) -> Option<ClassSymbol> {
        let java = self.model_class(id)?;
        // `FirJavaFacade.findClass`: class files with Kotlin metadata are not Java classes.
        if !java.is_from_source() && has_metadata_annotation(&java.annotations) {
            return None;
        }
        // A source session's facade only provides its sources (class files belong to the library
        // session).
        if matches!(self.kind, FacadeKind::Source(_)) && !java.is_from_source() {
            return None;
        }
        let outer = id.outer().and_then(|o| self.get_or_build(o));
        let origin = match (&java.origin, self.kind) {
            (JavaClassOrigin::Binary { root, .. }, _) => Origin::Java { root: root.0 },
            (JavaClassOrigin::Source { .. }, FacadeKind::Source(session)) => Origin::JavaSource { session },
            (JavaClassOrigin::Source { .. }, FacadeKind::Library) => panic!("Java source class {} in a library facade", id.as_string()),
        };
        let own: Box<[TypeParamId]> = java.type_parameters.iter().map(new_type_parameter).collect();
        let outer_info = outer.and_then(java_class_info);
        let mut stack = TypeParameterStack {
            own: SmallVec::new(),
            parent: outer_info.map(|i| &i.stack),
        };
        for (jp, p) in java.type_parameters.iter().zip(own.iter()) {
            stack.own.push((
                JavaTypeParameterRef {
                    owner: TypeParameterOwner::Class(id),
                    name: jp.name,
                },
                *p,
            ));
        }
        let is_static = java.modifiers.is_static;
        let mut all: Vec<TypeParamId> = own.to_vec();
        if !is_static {
            if let Some(o) = outer {
                all.extend(o.data().type_parameters.iter().copied());
            }
        }
        let kind = class_kind(&java);
        let modality = class_modality(&java);
        let mut flags = 0;
        if id.is_nested() && !is_static {
            flags |= sf::INNER;
        }
        if kind == ClassKind::Interface && !java.is_sealed {
            flags |= sf::FUN_INTERFACE;
        }
        let mut data = ClassData::new(id, origin, ClassLikeKind::Class(kind));
        data.type_parameters = all.into_boxed_slice();
        data.status
            .set(Status {
                visibility: visibility(java.modifiers.visibility),
                modality,
                flags,
            })
            .expect("fresh class");
        if modality == Modality::Sealed {
            let map = java_to_kotlin_class_map();
            let inheritors: Box<[ClassId]> = java
                .permitted_types
                .iter()
                .filter_map(|t| match t.classifier {
                    ktrs_java::model::JavaClassifier::Class(c) => Some(map.map_java_to_kotlin(c.as_fq_name()).unwrap_or(c)),
                    _ => None,
                })
                .collect();
            data.sealed_inheritors.set(inheritors).expect("fresh class");
        }
        let sym = ClassSymbol::alloc(data);
        for p in own.iter() {
            p.data().owner.set(TypeParamOwner::Class(sym)).expect("fresh type parameter");
        }
        let is_non_abstract_sealed = modality == Modality::Sealed && kind == ClassKind::Class && !java.modifiers.is_abstract;
        CLASS_INFOS.insert(
            sym,
            JavaClassInfo {
                facade: self,
                java,
                outer,
                own_type_parameters: own,
                stack,
                is_non_abstract_sealed,
                first_round_bounds: OnceLock::new(),
                unenhanced_supertypes: OnceLock::new(),
                default_qualifiers: OnceLock::new(),
            },
        );
        Some(sym)
    }

    /// `hasPackage`.
    pub fn has_package(&self, package: ktrs_sema::name::FqName) -> bool {
        match self.model.has_package(package) {
            Ok(b) => b,
            Err(e) => {
                self.report(format!("package {}: {e}", package.as_string()));
                false
            }
        }
    }
}

fn new_type_parameter(p: &JavaTypeParameter) -> TypeParamId {
    TypeParamId::alloc(TypeParamData {
        name: p.name,
        variance: Variance::Invariant,
        is_reified: false,
        owner: OnceLock::new(),
        bounds: OnceLock::new(),
        annotations: OnceLock::new(),
    })
}

/// `JavaClass.classKind`.
pub fn class_kind(c: &JavaClass) -> ClassKind {
    if c.is_annotation_type {
        ClassKind::AnnotationClass
    } else if c.is_interface {
        ClassKind::Interface
    } else if c.is_enum {
        ClassKind::EnumClass
    } else {
        ClassKind::Class
    }
}

/// `JavaClass.modality`.
pub fn class_modality(c: &JavaClass) -> Modality {
    if c.is_annotation_type || c.is_enum {
        Modality::Final
    } else if c.is_sealed {
        Modality::Sealed
    } else if c.modifiers.is_abstract {
        Modality::Abstract
    } else if c.modifiers.is_final {
        Modality::Final
    } else {
        Modality::Open
    }
}

/// `JavaModifierListOwner.modality` of a method.
fn member_modality(m: &JavaModifiers) -> Modality {
    if m.is_abstract {
        Modality::Abstract
    } else if m.is_final {
        Modality::Final
    } else {
        Modality::Open
    }
}

pub fn visibility(v: JavaVisibility) -> Visibility {
    match v {
        JavaVisibility::Public => Visibility::Public,
        JavaVisibility::Private => Visibility::Private,
        JavaVisibility::ProtectedAndPackage | JavaVisibility::ProtectedStatic => Visibility::ProtectedAndPackage,
        JavaVisibility::Package => Visibility::PackagePrivate,
        JavaVisibility::Local => Visibility::Local,
    }
}

// ----------------------------------------------------------------------------- header

fn is_header_complete(sym: ClassSymbol) -> bool {
    sym.data().supertypes.get().is_some()
}

/// Completes the header of a Java class (annotations, type parameter bounds, supertypes) unless
/// it is complete or in progress on this thread.
pub fn complete_header(sym: ClassSymbol) {
    if is_header_complete(sym) {
        return;
    }
    let Some(info) = java_class_info(sym) else { return };
    guarded(&HEADERS_IN_PROGRESS, sym, || {
        first_round_bounds(info);
        let facade = info.facade;
        declaration_annotations(sym, info);
        for (jp, p) in info.java.type_parameters.iter().zip(info.own_type_parameters.iter()) {
            if p.data().annotations.get().is_none() {
                let _ = p.data().annotations.set(convert_annotations(facade, &jp.annotations, false).into());
            }
        }
        if info.own_type_parameters.iter().any(|p| p.data().bounds.get().is_none()) {
            let bounds = signature::enhance_class_type_parameter_bounds(sym, info);
            for (p, b) in info.own_type_parameters.iter().zip(bounds) {
                let _ = p.data().bounds.set(b);
            }
        }
        let supertypes = signature::enhance_class_super_types(sym, info);
        let _ = sym.data().supertypes.set(supertypes);
    });
}

/// Annotations are published independently of this class's header. Class-literal
/// arguments retain DEFAULT conversion (including raw bounds erasure); racing
/// computations never wait on a recursive annotation/header initializer.
fn declaration_annotations(
    sym: ClassSymbol,
    info: &JavaClassInfo,
) -> &'static [ktrs_sema::symbols::AnnotationValue] {
    if sym.data().annotations.get().is_none() {
        let annotations = convert_annotations(
            info.facade,
            &info.java.annotations,
            info.java.is_deprecated_in_javadoc,
        );
        let _ = sym.data().annotations.set(annotations.into());
    }
    sym.data()
        .annotations
        .get()
        .expect("Java declaration annotations")
}

/// `FirJavaTypeParameter.performFirstRoundOfBoundsResolution` for the class's own parameters:
/// conversion without loading classes.
fn first_round_bounds(info: &'static JavaClassInfo) -> &'static [Box<[TypeId]>] {
    info.first_round_bounds.get_or_init(|| {
        let converter = JavaTypeConverter::new(info.facade, &info.stack);
        info.java
            .type_parameters
            .iter()
            .map(|jp| convert_bounds(&converter, jp, ConversionMode::TypeParameterBoundFirstRound))
            .collect()
    })
}

/// The Java bounds of a type parameter in `mode` (`Any!` when none are declared).
pub fn convert_bounds(converter: &JavaTypeConverter<'_>, jp: &JavaTypeParameter, mode: ConversionMode) -> Box<[TypeId]> {
    if jp.upper_bounds.is_empty() {
        return Box::new([any_flexible()]);
    }
    jp.upper_bounds
        .iter()
        .map(|b| converter.to_resolved_type(&JavaType::Classifier(b.clone()), mode))
        .collect()
}

/// Index of a class type parameter among its class's own parameters.
fn own_index(info: &JavaClassInfo, p: TypeParamId) -> Option<usize> {
    info.own_type_parameters.iter().position(|x| *x == p)
}

fn owner_class_info(p: TypeParamId) -> Option<(ClassSymbol, &'static JavaClassInfo)> {
    match p.data().owner.get() {
        Some(TypeParamOwner::Class(c)) => java_class_info(*c).map(|i| (*c, i)),
        _ => None,
    }
}

/// Bounds of a Java type parameter whose `bounds` are not published: completes the owner's header
/// unless it is in progress on this thread, then falls back to the first-round bounds.
pub fn type_parameter_bounds_or_partial(p: TypeParamId) -> &'static [TypeId] {
    if let Some(b) = p.data().bounds.get() {
        return b;
    }
    let Some((class, info)) = owner_class_info(p) else {
        panic!("bounds of type parameter {} requested before they were resolved", p.name().as_str())
    };
    complete_header(class);
    if let Some(b) = p.data().bounds.get() {
        return b;
    }
    let i = own_index(info, p).expect("own type parameter");
    &first_round_bounds(info)[i]
}

/// `bounds` as `eraseToUpperBound` sees them (published, first-round, or none).
pub fn type_parameter_bounds_for_erasure(p: TypeParamId) -> &'static [TypeId] {
    if let Some(b) = p.data().bounds.get() {
        return b;
    }
    match owner_class_info(p) {
        Some(_) => type_parameter_bounds_or_partial(p),
        None => &[],
    }
}

/// Supertypes of a Java class whose supertypes are not published: completes the header unless it
/// is in progress on this thread, then falls back to the unenhanced supertypes.
pub fn supertypes_or_partial(sym: ClassSymbol) -> &'static [TypeId] {
    complete_header(sym);
    if let Some(s) = sym.data().supertypes.get() {
        return s;
    }
    let info = java_class_info(sym).expect("Java class");
    if info.unenhanced_supertypes.get().is_none() {
        // Conversion can look up generic classes; do not hold an initializer while
        // recursively requesting another header.
        let supertypes = signature::unenhanced_super_types(info);
        let _ = info.unenhanced_supertypes.set(supertypes);
    }
    info.unenhanced_supertypes.get().expect("unenhanced Java supertypes")
}

// ----------------------------------------------------------------------------- members

/// Builds and publishes the declared members of a Java class (`FirLazyJavaDeclarationList`).
/// Does nothing for other classes or when already done.
pub fn ensure_members(sym: ClassSymbol) {
    if sym.data().members.get().is_some() {
        return;
    }
    let Some(info) = java_class_info(sym) else { return };
    complete_header(sym);
    guarded(&MEMBERS_IN_PROGRESS, sym, || {
        let members = build_members(sym, info);
        let _ = sym.data().members.set(members);
    });
}

/// The declared members of a class, built first for a Java class whose members are not yet
/// (`FirLazyJavaDeclarationList`). Use instead of `members.get()` wherever Java classes reach.
pub fn class_members(sym: ClassSymbol) -> Option<&'static ktrs_sema::symbols::ClassMembers> {
    ensure_members(sym);
    sym.data().members.get()
}

/// `FirClass.defaultType()`.
pub fn default_type(sym: ClassSymbol) -> TypeId {
    let args: Args = sym
        .data()
        .type_parameters
        .iter()
        .map(|p| Projection::Invariant(TypeId::type_parameter(*p, false)))
        .collect();
    TypeId::class(sym.class_id(), args, false)
}

struct MemberBuilder {
    sym: ClassSymbol,
    origin: Origin,
    members: ClassMembers,
    /// `dispatchReceiverType` of constructors of inner classes: the outer class type.
    constructor_dispatch_receiver: Option<TypeId>,
}

impl MemberBuilder {
    fn add(&mut self, s: CallableSymbol, is_static: bool) {
        let map = if is_static {
            &mut self.members.static_callables
        } else {
            &mut self.members.callables
        };
        map.entry(s.name()).or_default().push(s);
    }

    #[allow(clippy::too_many_arguments)]
    fn alloc(
        &self,
        kind: CallableKind,
        name: Name,
        java_kind: JavaMemberKind,
        stack: &'static TypeParameterStack<'static>,
        own_type_parameters: &[TypeParamId],
        class_type_parameters: bool,
        status: Status,
        signature: Signature,
        return_type: TypeId,
        annotations: Vec<ktrs_sema::symbols::AnnotationValue>,
        constant: Option<ConstValue>,
        is_primary: bool,
        is_java_record_component: bool,
    ) -> CallableSymbol {
        let class_id = self.sym.class_id();
        let mut data = CallableData::new(kind, CallableId::member(class_id, name), self.origin);
        let mut tps: Vec<TypeParamId> = Vec::new();
        if class_type_parameters {
            // `classTypeParameters = firJavaClass.typeParameters.filterIsInstance<FirTypeParameter>()`:
            // the class's own type parameters, not the outer ones an inner class captures.
            tps.extend(self.sym.data().type_parameters.iter().copied().filter(|p| crate::session::is_own_type_parameter(*p, self.sym)));
        }
        tps.extend(own_type_parameters.iter().copied());
        data.type_parameters = tps.into_boxed_slice();
        if kind == CallableKind::Constructor {
            data.dispatch_receiver_type = self.constructor_dispatch_receiver;
        }
        let s = CallableSymbol::alloc(data);
        for p in own_type_parameters {
            p.data().owner.set(TypeParamOwner::Callable(s)).expect("fresh type parameter");
        }
        let d = s.data();
        d.status.set(status).expect("fresh symbol");
        d.signature.set(signature).expect("fresh symbol");
        d.return_type.set(return_type).expect("fresh symbol");
        d.annotations.set(annotations.into()).expect("fresh symbol");
        d.constant.set(constant.map(Box::new)).expect("fresh symbol");
        MEMBER_INFOS.insert(
            s,
            JavaMemberInfo {
                class: self.sym,
                kind: java_kind,
                stack,
                is_primary,
                is_java_record_component,
            },
        );
        s
    }
}

fn status(visibility: Visibility, modality: Modality, flags: u32) -> Status {
    Status { visibility, modality, flags }
}

/// Allocates a member's own type parameters and pushes them on a stack derived from the class's.
fn member_type_parameters(
    info: &'static JavaClassInfo,
    owner: TypeParameterOwner,
    params: &[JavaTypeParameter],
) -> (&'static TypeParameterStack<'static>, Vec<TypeParamId>) {
    if params.is_empty() {
        return (&info.stack, Vec::new());
    }
    let ids: Vec<TypeParamId> = params.iter().map(new_type_parameter).collect();
    let mut stack = TypeParameterStack::child(&info.stack);
    for (jp, p) in params.iter().zip(&ids) {
        stack.own.push((JavaTypeParameterRef { owner, name: jp.name }, *p));
    }
    let stack: &'static TypeParameterStack<'static> = Box::leak(Box::new(stack));
    let converter = JavaTypeConverter::new(info.facade, stack);
    for (jp, p) in params.iter().zip(&ids) {
        // Unenhanced bounds (`FirJavaTypeParameter.initialBounds`, as the override checker sees them).
        p.data()
            .bounds
            .set(convert_bounds(&converter, jp, ConversionMode::Default))
            .expect("fresh type parameter");
        p.data()
            .annotations
            .set(convert_annotations(info.facade, &jp.annotations, false).into())
            .expect("fresh type parameter");
    }
    (stack, ids)
}

fn value_param(name: Name, ty: TypeId, vararg_element: Option<TypeId>, has_default: bool) -> ValueParam {
    ValueParam {
        name,
        ty,
        vararg_element,
        has_default,
        is_crossinline: false,
        is_noinline: false,
        symbol: None,
    }
}

/// The element type of a converted array type (`arrayElementType` of its lower bound).
pub fn array_element_type(t: TypeId) -> Option<TypeId> {
    let lower = t.lower_bound_if_flexible();
    let TypeKind::Class { class, args, .. } = lower.kind() else {
        return None;
    };
    let ids = standard_class_ids();
    if *class == ids.array {
        return args.first().and_then(|a| a.type_or_none());
    }
    ids.primitive_array_type_by_element_type
        .iter()
        .find(|(_, a)| *a == class)
        .map(|(e, _)| TypeId::class(*e, Args::new(), false))
}

fn build_members(sym: ClassSymbol, info: &'static JavaClassInfo) -> ClassMembers {
    let java = &*info.java;
    let facade = info.facade;
    let class_id = sym.class_id();
    let class_status = *sym.data().status.get().expect("Java class status");
    let is_inner = class_status.has(sf::INNER);
    let mut b = MemberBuilder {
        sym,
        origin: sym.data().origin,
        members: ClassMembers::default(),
        constructor_dispatch_receiver: if is_inner { info.outer.map(default_type) } else { None },
    };
    let class_converter = JavaTypeConverter::new(facade, &info.stack);
    let is_annotation = java.is_annotation_type;

    for (i, f) in java.fields.iter().enumerate() {
        let annotations = convert_annotations(facade, &f.annotations, f.is_deprecated_in_javadoc);
        let is_static = f.modifiers.is_static;
        let flags = if is_static { sf::STATIC } else { 0 };
        if f.is_enum_entry {
            let ty = class_converter.to_resolved_type(&f.ty, ConversionMode::AnnotationMember);
            let s = b.alloc(
                CallableKind::EnumEntry,
                f.name,
                JavaMemberKind::Field(i),
                &info.stack,
                &[],
                false,
                status(visibility(f.modifiers.visibility), Modality::Final, flags),
                Signature::default(),
                ty,
                annotations,
                None,
                false,
                false,
            );
            b.members.enum_entries.push(s);
            b.add(s, is_static);
        } else {
            let ty = class_converter.to_resolved_type(&f.ty, ConversionMode::Default);
            let flags = flags | if f.modifiers.is_final { 0 } else { sf::IS_VAR };
            let s = b.alloc(
                CallableKind::Field,
                f.name,
                JavaMemberKind::Field(i),
                &info.stack,
                &[],
                false,
                status(visibility(f.modifiers.visibility), Modality::Final, flags),
                Signature::default(),
                ty,
                annotations,
                f.initializer_value.as_ref().map(constant),
                false,
                false,
            );
            b.add(s, is_static);
        }
    }

    // Annotation constructor parameters: `value` first, then the others in order.
    let mut annotation_value_param: Option<ValueParam> = None;
    let mut annotation_params: Vec<ValueParam> = Vec::new();
    let mode_for = |name: Name| {
        if !is_annotation {
            ConversionMode::Default
        } else if name.as_str() == "value" {
            ConversionMode::AnnotationConstructorParameter
        } else {
            ConversionMode::AnnotationMember
        }
    };

    for (i, m) in java.methods.iter().enumerate() {
        if is_object_method_in_interface(java, m) {
            continue;
        }
        let (stack, own) = member_type_parameters(
            info,
            TypeParameterOwner::Method {
                class: class_id,
                index: i as u32,
            },
            &m.type_parameters,
        );
        let converter = JavaTypeConverter::new(facade, stack);
        let member_mode = if is_annotation {
            ConversionMode::AnnotationMember
        } else {
            ConversionMode::Default
        };
        let return_type = converter.to_resolved_type(&m.return_type, member_mode);
        let value_parameters = java_value_parameters(&converter, &m.value_parameters);
        let mut flags = 0;
        if m.modifiers.is_static {
            flags |= sf::STATIC;
        }
        if m.is_native {
            flags |= sf::EXTERNAL;
        }
        let is_record_component = java.is_record && m.value_parameters.is_empty() && java.record_components.iter().any(|c| c.name == m.name);
        let s = b.alloc(
            CallableKind::Function,
            m.name,
            JavaMemberKind::Method(i),
            stack,
            &own,
            false,
            status(visibility(m.modifiers.visibility), member_modality(&m.modifiers), flags),
            Signature {
                receiver: None,
                context_parameters: SmallVec::new(),
                value_parameters,
            },
            return_type,
            convert_annotations(facade, &m.annotations, m.is_deprecated_in_javadoc),
            None,
            false,
            is_record_component,
        );
        b.add(s, m.modifiers.is_static);
        if is_annotation {
            let ty = converter.to_resolved_type(&m.return_type, mode_for(m.name));
            let is_vararg = matches!(m.return_type, JavaType::Array(_)) && m.name.as_str() == "value";
            let element = if is_vararg { array_element_type(ty) } else { None };
            let p = value_param(m.name, ty, element, m.annotation_parameter_default_value.is_some());
            if m.name.as_str() == "value" {
                annotation_value_param = Some(p);
            } else {
                annotation_params.push(p);
            }
        }
    }

    let class_type = default_type(sym);
    let ctor_flags = if is_inner { sf::INNER } else { 0 };
    let class_name = class_id.short_name();
    let alloc_ctor = |b: &mut MemberBuilder,
                      kind: JavaMemberKind,
                      stack: &'static TypeParameterStack<'static>,
                      own: &[TypeParamId],
                      vis: Visibility,
                      flags: u32,
                      params: SmallVec<[ValueParam; 2]>,
                      annotations: Vec<ktrs_sema::symbols::AnnotationValue>,
                      is_primary: bool| {
        let s = b.alloc(
            CallableKind::Constructor,
            class_name,
            kind,
            stack,
            own,
            true,
            status(vis, Modality::Final, flags),
            Signature {
                receiver: None,
                context_parameters: SmallVec::new(),
                value_parameters: params,
            },
            class_type,
            annotations,
            None,
            is_primary,
            false,
        );
        b.members.constructors.push(s);
    };

    if java.constructors.is_empty() && class_kind(java) == ClassKind::Class && !java.is_record && java.has_default_constructor {
        alloc_ctor(
            &mut b,
            JavaMemberKind::DefaultConstructor,
            &info.stack,
            &[],
            class_status.visibility,
            ctor_flags,
            SmallVec::new(),
            Vec::new(),
            true,
        );
    }
    for (i, c) in java.constructors.iter().enumerate() {
        let (stack, own) = member_type_parameters(
            info,
            TypeParameterOwner::Constructor {
                class: class_id,
                index: i as u32,
            },
            &c.type_parameters,
        );
        let converter = JavaTypeConverter::new(facade, stack);
        let params = java_value_parameters(&converter, &c.value_parameters);
        let is_primary = java.is_record
            && c.value_parameters.len() == java.record_components.len()
            && c.value_parameters
                .iter()
                .zip(&java.record_components)
                .all(|(p, rc)| p.name == Some(rc.name));
        alloc_ctor(
            &mut b,
            JavaMemberKind::Constructor(i),
            stack,
            &own,
            visibility(c.modifiers.visibility),
            ctor_flags,
            params,
            convert_annotations(facade, &c.annotations, c.is_deprecated_in_javadoc),
            is_primary,
        );
    }

    if java.is_enum {
        let ids = standard_class_ids();
        let enum_type = TypeId::class(class_id, Args::new(), false);
        let st = status(Visibility::Public, Modality::Final, sf::STATIC | sf::HAS_STABLE_PARAMETER_NAMES);
        let values = b.alloc(
            CallableKind::Function,
            known::VALUES,
            JavaMemberKind::EnumValues,
            &info.stack,
            &[],
            false,
            st,
            Signature::default(),
            TypeId::class(ids.array, smallvec::smallvec![Projection::Invariant(enum_type)], false),
            Vec::new(),
            None,
            false,
            false,
        );
        b.add(values, true);
        let value_of = b.alloc(
            CallableKind::Function,
            known::VALUE_OF,
            JavaMemberKind::EnumValueOf,
            &info.stack,
            &[],
            false,
            st,
            Signature {
                receiver: None,
                context_parameters: SmallVec::new(),
                value_parameters: smallvec::smallvec![value_param(
                    Name::new("value"),
                    ktrs_sema::typesystem::type_utils::standard_types().string,
                    None,
                    false
                )],
            },
            enum_type,
            Vec::new(),
            None,
            false,
            false,
        );
        b.add(value_of, true);
        let entries = b.alloc(
            CallableKind::Property,
            known::ENTRIES,
            JavaMemberKind::EnumEntries,
            &info.stack,
            &[],
            false,
            status(Visibility::Public, Modality::Final, sf::STATIC),
            Signature::default(),
            TypeId::class(ids.enum_entries, smallvec::smallvec![Projection::Invariant(enum_type)], false),
            Vec::new(),
            None,
            false,
            false,
        );
        entries.data().accessors.set(PropertyAccessors::default()).expect("fresh symbol");
        b.add(entries, true);
    }

    if is_annotation {
        let mut params: SmallVec<[ValueParam; 2]> = SmallVec::new();
        params.extend(annotation_value_param);
        params.extend(annotation_params);
        alloc_ctor(
            &mut b,
            JavaMemberKind::AnnotationConstructor,
            &info.stack,
            &[],
            Visibility::Public,
            sf::HAS_STABLE_PARAMETER_NAMES,
            params,
            Vec::new(),
            true,
        );
    }

    // Records from sources get their accessors and canonical constructor generated (class files
    // contain them).
    if java.is_record && java.is_from_source() {
        for (i, rc) in java.record_components.iter().enumerate() {
            let has_accessor = java.methods.iter().any(|m| m.name == rc.name && m.value_parameters.is_empty());
            if has_accessor {
                continue;
            }
            let ty = class_converter.to_resolved_type(&rc.ty, ConversionMode::Default);
            let s = b.alloc(
                CallableKind::Function,
                rc.name,
                JavaMemberKind::RecordComponentAccessor(i),
                &info.stack,
                &[],
                false,
                status(Visibility::Public, Modality::Final, 0),
                Signature::default(),
                ty,
                Vec::new(),
                None,
                false,
                true,
            );
            b.add(s, false);
        }
        let has_primary = b.members.constructors.iter().any(|c| java_member_info(*c).is_some_and(|i| i.is_primary));
        if !has_primary {
            let params: SmallVec<[ValueParam; 2]> = java
                .record_components
                .iter()
                .map(|rc| {
                    let ty = class_converter.to_resolved_type(&rc.ty, ConversionMode::Default);
                    let element = if rc.is_vararg { array_element_type(ty) } else { None };
                    value_param(rc.name, ty, element, false)
                })
                .collect();
            alloc_ctor(
                &mut b,
                JavaMemberKind::RecordConstructor,
                &info.stack,
                &[],
                Visibility::Public,
                0,
                params,
                Vec::new(),
                true,
            );
        }
    }
    // Nested classifiers (`existingNestedClassifierNames`).
    for n in &java.inner_class_names {
        b.members.classifiers.insert(*n, class_id.nested(*n));
    }
    b.members
}

fn java_value_parameters(converter: &JavaTypeConverter<'_>, params: &[ktrs_java::model::JavaValueParameter]) -> SmallVec<[ValueParam; 2]> {
    params
        .iter()
        .enumerate()
        .map(|(index, p)| {
            let ty = converter.to_resolved_type(&p.ty, ConversionMode::Default);
            let element = if p.is_vararg { array_element_type(ty) } else { None };
            value_param(p.name.unwrap_or_else(|| Name::new(&format!("p{index}"))), ty, element, false)
        })
        .collect()
}

#[cfg(test)]
mod annotation_lookup_tests {
    use super::*;
    use crate::java::provider::JavaSourceSymbolProvider;
    use crate::java::session::{JavaLanguageSettings, LibraryJavaSession};
    use crate::providers::SymbolProvider;
    use ktrs_java::JavaSourceFile;

    #[test]
    fn meta_annotation_lookup_does_not_complete_headers() {
        let cp = ktrs_jvm::Classpath::from_shared(Vec::new());
        let provider = Arc::new(JavaSourceSymbolProvider::new(
            SessionId(1),
            &cp,
            // One file per class: a source class is found through the file named after it.
            vec![
                JavaSourceFile { path: "Self.java".into(), text: Some("package raw; @Self @Other @interface Self {}".into()) },
                JavaSourceFile { path: "Other.java".into(), text: Some("package raw; @Self @interface Other {}".into()) },
            ],
            None,
        ));
        let session = Box::leak(Box::new(LibraryJavaSession::new(
            JavaLanguageSettings::default(),
        )));
        session.bind(vec![provider.clone()]);
        provider.facade.bind(session);
        let id = ktrs_sema::class_id!("raw/Self");
        let annotations = session.class_annotations(id).unwrap();
        assert_eq!(annotations.len(), 2);
        let sym = provider.facade.get_or_build(id).unwrap();
        let info = java_class_info(sym).unwrap();
        assert!(sym.data().supertypes.get().is_none());
        assert!(info.default_qualifiers.get().is_none());
        let resolver =
            crate::java::enhancement::qualifier_resolver::TypeQualifierResolver::new(session);
        assert!(
            resolver
                .extract_and_merge_default_qualifiers(None, annotations, false)
                .is_none()
        );
        for name in ["raw/Self", "raw/Other"] {
            let sym = provider
                .facade
                .get_or_build(ClassId::from_string(name))
                .unwrap();
            assert!(sym.data().supertypes.get().is_none());
            assert!(
                java_class_info(sym)
                    .unwrap()
                    .default_qualifiers
                    .get()
                    .is_none()
            );
        }
        assert!(
            provider
                .class_like(id)
                .unwrap()
                .data()
                .supertypes
                .get()
                .is_some()
        );
        assert!(provider.facade.errors().is_empty());
    }
}
