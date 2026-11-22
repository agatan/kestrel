//! Symbols of local declarations (`FirLocalPropertySymbol`, local `FirNamedFunctionSymbol`,
//! `FirValueParameterSymbol`, `FirAnonymousFunctionSymbol`, local `FirRegularClassSymbol`,
//! `FirAnonymousObjectSymbol`), created when body resolution visits the declaration, and the
//! registry of local classes (their `ClassId`s are unique, see `ClassId::new_local_unique`).
//!
//! The header phases of local classes (`runAllPhasesForLocalClassLikeDeclarations`) are run
//! here on demand: members are registered like `SourceProvider` does, supertypes and member
//! signatures are resolved with the body's type resolver, statuses follow the declared
//! modifiers.

use std::sync::LazyLock;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, DeclRef, Modality, Modifiers, Visibility};
use ktrs_sema::name::{CallableId, ClassId, FqName, Name};
use ktrs_sema::symbols::{
    status_flags as sf, CallableData, CallableKind, CallableSymbol, ClassData, ClassLikeKind, ClassMembers, ClassSymbol, Origin, PropertyAccessors, Status,
    TypeParamData, TypeParamOwner,
};
use ktrs_sema::types::{TypeId, TypeParamId};

use crate::member_scopes::concurrent::ShardedMap;

use super::transformer::BodyResolver;
use super::LocalSymbol;

static LOCAL_CLASSES: LazyLock<ShardedMap<ClassId, ClassSymbol>> = LazyLock::new(ShardedMap::new);

/// The symbol of a local class id (`ConeClassLookupTagWithFixedSymbol.toSymbol`).
pub fn local_class(id: ClassId) -> Option<ClassSymbol> {
    LOCAL_CLASSES.get(&id)
}

/// Status of a local declaration from its declared modifiers (`FirStatusResolver.resolveStatus`
/// with `isLocal = true`).
pub fn local_status(m: Modifiers, is_member_of_local_class: bool, class_kind: Option<ClassKind>) -> Status {
    let visibility = if m.has(Modifiers::PRIVATE) {
        Visibility::Private
    } else if m.has(Modifiers::PROTECTED) {
        Visibility::Protected
    } else if m.has(Modifiers::INTERNAL) {
        Visibility::Internal
    } else if is_member_of_local_class {
        Visibility::Public
    } else {
        Visibility::Local
    };
    let modality = if m.has(Modifiers::SEALED) {
        Modality::Sealed
    } else if m.has(Modifiers::ABSTRACT) {
        Modality::Abstract
    } else if m.has(Modifiers::OPEN) {
        Modality::Open
    } else if class_kind == Some(ClassKind::Interface) {
        Modality::Abstract
    } else {
        Modality::Final
    };
    let mut flags = 0;
    for (bit, flag) in [
        (Modifiers::OVERRIDE, sf::OVERRIDE),
        (Modifiers::OPERATOR, sf::OPERATOR),
        (Modifiers::INFIX, sf::INFIX),
        (Modifiers::INLINE, sf::INLINE),
        (Modifiers::TAILREC, sf::TAILREC),
        (Modifiers::EXTERNAL, sf::EXTERNAL),
        (Modifiers::CONST, sf::CONST),
        (Modifiers::LATEINIT, sf::LATEINIT),
        (Modifiers::INNER, sf::INNER),
        (Modifiers::COMPANION, sf::COMPANION),
        (Modifiers::DATA, sf::DATA),
        (Modifiers::SUSPEND, sf::SUSPEND),
        (Modifiers::FUN, sf::FUN_INTERFACE),
        (Modifiers::VALUE, sf::VALUE_CLASS),
        (Modifiers::STATIC, sf::STATIC),
    ] {
        if m.has(bit) {
            flags |= flag;
        }
    }
    Status { visibility, modality, flags }
}

impl BodyResolver {
    /// `FirStatusResolver.resolveModality` of a member of a local class without a modality
    /// modifier: a member of an interface is open with a body and abstract without one (final
    /// when private), an `override` member is open. `None`: the modality of `local_status`.
    pub(super) fn local_member_default_modality(&self, d: &ktrs_sema::hir::Decl, container: Option<ClassSymbol>) -> Option<Modality> {
        let m = d.modifiers;
        if !matches!(d.kind, DeclKind::Function(_) | DeclKind::Property(_)) || m.has(Modifiers::STATIC) {
            return None;
        }
        if m.has(Modifiers::SEALED) || m.has(Modifiers::ABSTRACT) || m.has(Modifiers::OPEN) || m.has(Modifiers::FINAL) {
            return None;
        }
        let in_interface = container.is_some_and(|c| c.data().like == ktrs_sema::symbols::ClassLikeKind::Class(ClassKind::Interface));
        if in_interface {
            if m.has(Modifiers::PRIVATE) {
                return Some(Modality::Final);
            }
            let has_body = match &d.kind {
                DeclKind::Function(f) => f.body.is_some(),
                DeclKind::Property(p) => {
                    let accessor_body = |a: Option<DeclId>| a.is_some_and(|a| matches!(&self.arena.decls[a.idx()].kind, DeclKind::PropertyAccessor(x) if x.body.is_some()));
                    p.initializer.is_some() || accessor_body(p.getter) || accessor_body(p.setter)
                }
                _ => true,
            };
            return Some(if has_body { Modality::Open } else { Modality::Abstract });
        }
        m.has(Modifiers::OVERRIDE).then_some(Modality::Open)
    }

    fn local_origin(&self, decl: DeclId) -> Origin {
        Origin::Local { session: self.session, file: self.file.id, body: self.body_id.expect("local declaration outside a body"), decl }
    }

    /// Creates (once) the symbol of a local variable, value parameter or anonymous function of
    /// the current arena.
    pub fn create_local_variable_symbol(&mut self, decl: DeclId, name: Name, kind: CallableKind) -> CallableSymbol {
        if let Some(LocalSymbol::Callable(c)) = self.local_symbol(decl) {
            return c;
        }
        let mut data = CallableData::new(kind, CallableId::top_level(FqName::ROOT, name), self.local_origin(decl));
        data.dispatch_class = None;
        let m = self.arena.decls[decl.idx()].modifiers;
        let mut status = local_status(m, false, None);
        if let DeclKind::Property(p) = &self.arena.decls[decl.idx()].kind {
            if p.is_var {
                status.flags |= sf::IS_VAR;
            }
        }
        let _ = data.status.set(status);
        let _ = data.annotations.set(Box::new([]));
        let sym = CallableSymbol::alloc(data);
        self.local_symbols[decl.idx()] = Some(LocalSymbol::Callable(sym));
        sym
    }

    /// The accessor and backing field symbols of a delegated local variable (its getter and
    /// setter call `getValue`/`setValue` of the delegate).
    pub fn create_local_variable_accessor_symbols(&mut self, decl: DeclId, sym: CallableSymbol) {
        let d = self.arena.decls[decl.idx()].clone();
        let DeclKind::Property(p) = &d.kind else { return };
        let status = *sym.data().status.get().expect("local variable status");
        let mut accessors = PropertyAccessors::default();
        for (acc, prefix) in [(p.getter, "get"), (p.setter, "set")] {
            let Some(a) = acc else { continue };
            let name = Name::new(&format!("<{prefix}-{}>", d.name.as_str()));
            let s = CallableSymbol::alloc(CallableData::new(CallableKind::PropertyAccessor, CallableId::top_level(FqName::ROOT, name), self.local_origin(a)));
            let _ = s.data().status.set(status);
            let _ = s.data().annotations.set(Box::new([]));
            self.local_symbols[a.idx()] = Some(LocalSymbol::Callable(s));
            if prefix == "get" {
                accessors.getter = Some(s);
            } else {
                accessors.setter = Some(s);
            }
        }
        if let Some(f) = p.backing_field {
            let s = CallableSymbol::alloc(CallableData::new(CallableKind::Field, sym.data().id, self.local_origin(f)));
            let _ = s.data().status.set(status);
            self.local_symbols[f.idx()] = Some(LocalSymbol::Callable(s));
            accessors.backing_field = Some(s);
        }
        let _ = sym.data().accessors.set(accessors);
    }

    /// Creates the type parameter symbols of a local declaration (bounds are resolved by
    /// [`Self::resolve_local_type_parameter_bounds`]).
    pub fn create_local_type_parameters(&mut self, params: &[DeclId]) -> Box<[TypeParamId]> {
        params
            .iter()
            .map(|&p| {
                if let Some(LocalSymbol::TypeParameter(t)) = self.local_symbol(p) {
                    return t;
                }
                let decl = &self.arena.decls[p.idx()];
                let (variance, is_reified) = match &decl.kind {
                    DeclKind::TypeParameter(t) => (t.variance, t.is_reified),
                    other => panic!("type parameter expected, got {other:?}"),
                };
                let id = TypeParamId::alloc(TypeParamData {
                    name: decl.name,
                    variance,
                    is_reified,
                    owner: Default::default(),
                    bounds: Default::default(),
                    annotations: Default::default(),
                });
                self.local_symbols[p.idx()] = Some(LocalSymbol::TypeParameter(id));
                id
            })
            .collect()
    }

    /// Resolves the bounds of local type parameters (`Any?` when none is declared).
    pub fn resolve_local_type_parameter_bounds(&mut self, params: &[DeclId]) {
        for &p in params {
            let Some(LocalSymbol::TypeParameter(id)) = self.local_symbol(p) else { continue };
            if id.data().bounds.get().is_some() {
                continue;
            }
            let DeclKind::TypeParameter(tp) = &self.arena.decls[p.idx()].kind else { continue };
            let bounds: Vec<TypeId> = tp
                .bounds
                .clone()
                .into_iter()
                .map(|b| self.resolve_type_ref_in_body(b).unwrap_or_else(|| self.builtin_types().nullable_any))
                .collect();
            let bounds: Box<[TypeId]> = if bounds.is_empty() { Box::new([self.builtin_types().nullable_any]) } else { bounds.into() };
            let _ = id.data().bounds.set(bounds);
        }
    }

    /// Creates the symbol of a local function (`FirNamedFunctionSymbol` with local visibility).
    pub fn create_local_function_symbol(&mut self, decl: DeclId, dispatch_class: Option<ClassId>, is_member: bool) -> CallableSymbol {
        if let Some(LocalSymbol::Callable(c)) = self.local_symbol(decl) {
            return c;
        }
        let d = self.arena.decls[decl.idx()].clone();
        let (kind, tps): (CallableKind, Vec<DeclId>) = match &d.kind {
            DeclKind::Function(f) => (CallableKind::Function, f.type_parameters.to_vec()),
            DeclKind::Property(p) => (CallableKind::Property, p.type_parameters.to_vec()),
            DeclKind::Constructor(_) => (CallableKind::Constructor, Vec::new()),
            other => panic!("not a local callable: {other:?}"),
        };
        let id = match dispatch_class {
            Some(c) => CallableId::member(c, d.name),
            None => CallableId::top_level(self.file.package, d.name),
        };
        let mut data = CallableData::new(kind, id, self.local_origin(decl));
        data.dispatch_class = dispatch_class;
        data.type_parameters = self.create_local_type_parameters(&tps);
        let mut status = local_status(d.modifiers, is_member, None);
        if let Some(modality) = self.local_member_default_modality(&d, dispatch_class.filter(|_| is_member).and_then(local_class)) {
            status.modality = modality;
        }
        if let DeclKind::Property(p) = &d.kind {
            if p.is_var {
                status.flags |= sf::IS_VAR;
            }
        }
        // An overriding member function gets its status with the member headers
        // (`resolve_local_override_status`): `operator` and `infix` come from the members it
        // overrides, which are known once the supertypes of the class are resolved.
        let status_from_overridden = is_member
            && kind == CallableKind::Function
            && d.modifiers.has(Modifiers::OVERRIDE)
            && !(d.modifiers.has(Modifiers::OPERATOR) && d.modifiers.has(Modifiers::INFIX));
        if !status_from_overridden {
            let _ = data.status.set(status);
        }
        let _ = data.annotations.set(Box::new([]));
        let tp_ids = data.type_parameters.clone();
        let sym = CallableSymbol::alloc(data);
        for p in tp_ids.iter() {
            let _ = p.data().owner.set(TypeParamOwner::Callable(sym));
        }
        if status_from_overridden {
            crate::member_scopes::register_local_raw_status(
                sym,
                crate::member_scopes::RawStatus { visibility: Some(status.visibility), modality: Some(status.modality), is_static: false, is_expect: false },
            );
        }
        if let DeclKind::Property(p) = &d.kind {
            let mut accessors = PropertyAccessors::default();
            for (acc, prefix) in [(p.getter, "get"), (p.setter, "set")] {
                if let Some(a) = acc {
                    let name = Name::new(&format!("<{prefix}-{}>", d.name.as_str()));
                    let s = CallableSymbol::alloc(CallableData::new(CallableKind::PropertyAccessor, CallableId { name, ..id }, self.local_origin(a)));
                    let _ = s.data().status.set(status);
                    self.local_symbols[a.idx()] = Some(LocalSymbol::Callable(s));
                    if prefix == "get" {
                        accessors.getter = Some(s);
                    } else {
                        accessors.setter = Some(s);
                    }
                }
            }
            if let Some(f) = p.backing_field {
                let s = CallableSymbol::alloc(CallableData::new(CallableKind::Field, id, self.local_origin(f)));
                let field = &self.arena.decls[f.idx()];
                if let DeclKind::BackingField { is_default: false, .. } = field.kind {
                    // An explicit field has its own (private by default) status.
                    let _ = s.data().status.set(local_status(field.modifiers, is_member, None));
                    crate::member_scopes::register_local_explicit_backing_field(s);
                } else {
                    let _ = s.data().status.set(status);
                }
                self.local_symbols[f.idx()] = Some(LocalSymbol::Callable(s));
                accessors.backing_field = Some(s);
            }
            let _ = sym.data().accessors.set(accessors);
        }
        self.local_symbols[decl.idx()] = Some(LocalSymbol::Callable(sym));
        sym
    }

    /// Creates the symbol of a local class or anonymous object and the symbols of its members
    /// (`runAllPhasesForLocalClassLikeDeclarations`: registration part).
    pub fn create_local_class_symbol(&mut self, decl: DeclId, outer: Option<ClassId>) -> ClassSymbol {
        if let Some(LocalSymbol::Class(c)) = self.local_symbol(decl) {
            return c;
        }
        let d = self.arena.decls[decl.idx()].clone();
        let (c, like) = match &d.kind {
            DeclKind::Class(c) => (c.clone(), ClassLikeKind::Class(c.class_kind)),
            DeclKind::AnonymousObject(c) => (c.clone(), ClassLikeKind::AnonymousObject),
            other => panic!("not a local class: {other:?}"),
        };
        let class_id = match outer {
            Some(o) => o.nested(d.name),
            None => ClassId::new_local_unique(self.file.package, FqName::ROOT.child(if d.name.as_str().is_empty() { Name::new("<anonymous>") } else { d.name })),
        };
        let mut data = ClassData::new(class_id, self.local_origin(decl), like);
        // FIR: own type parameters followed by the `FirOuterClassTypeParameterRef`s of the enclosing
        // functions and classes (`appendOuterTypeParameters`), so that `object : Base<T> {}` in
        // `fun <T> f()` has the type `<anonymous><T>` and a call `f<Int>()` substitutes it.
        let own_type_parameters = self.create_local_type_parameters(&c.type_parameters);
        let mut type_parameters = own_type_parameters.to_vec();
        for r in &c.outer_type_parameters {
            let p = match *r {
                DeclRef::Local(tp) => self.create_local_type_parameters(&[tp])[0],
                DeclRef::File(tp) => match self.file_decl_symbol(tp) {
                    Some(crate::source_provider::DeclSymbol::TypeParameter(id)) => id,
                    other => panic!("outer type parameter {tp:?} resolved to {other:?}"),
                },
            };
            if !type_parameters.contains(&p) {
                type_parameters.push(p);
            }
        }
        data.type_parameters = type_parameters.into_boxed_slice();
        let mut status = local_status(d.modifiers, outer.is_some(), Some(c.class_kind));
        if outer.is_none() {
            status.visibility = Visibility::Local;
        }
        let _ = data.status.set(status);
        let _ = data.annotations.set(Box::new([]));
        data.companion = c.companion.map(|cd| self.arena.decls[cd.idx()].name);
        let sym = ClassSymbol::alloc(data);
        for p in own_type_parameters.iter() {
            let _ = p.data().owner.set(TypeParamOwner::Class(sym));
        }
        self.local_symbols[decl.idx()] = Some(LocalSymbol::Class(sym));
        LOCAL_CLASSES.insert_if_absent(class_id, sym);
        self.local_classes_by_hir_id.entry(c.class_id).or_default().push(sym);
        crate::member_scopes::provider::register_local_class_delegate_fields(sym, c.delegate_fields.iter().map(|(index, _)| *index).collect());
        let mut members = ClassMembers::default();
        for &m in &c.declarations {
            let md = self.arena.decls[m.idx()].clone();
            match &md.kind {
                DeclKind::Class(_) => {
                    let n = self.create_local_class_symbol(m, Some(class_id));
                    members.classifiers.insert(md.name, n.class_id());
                }
                DeclKind::Constructor(_) => {
                    let s = self.create_local_function_symbol(m, Some(class_id), true);
                    members.constructors.push(s);
                }
                DeclKind::Function(_) | DeclKind::Property(_) => {
                    let s = self.create_local_function_symbol(m, Some(class_id), true);
                    members.callables.entry(md.name).or_default().push(s);
                }
                DeclKind::EnumEntry { .. } => {
                    let mut data = CallableData::new(CallableKind::EnumEntry, CallableId::member(class_id, md.name), self.local_origin(m));
                    let _ = data.status.set(local_status(md.modifiers, true, None));
                    data.dispatch_class = Some(class_id);
                    let s = CallableSymbol::alloc(data);
                    self.local_symbols[m.idx()] = Some(LocalSymbol::Callable(s));
                    members.enum_entries.push(s);
                    members.callables.entry(md.name).or_default().push(s);
                }
                _ => {}
            }
        }
        let _ = sym.data().members.set(members);
        sym
    }

    /// Resolves the supertypes of a local class (`FirSupertypeResolverTransformer` for local
    /// classes): declared supertype refs, `Any` when none is declared.
    pub fn resolve_local_class_supertypes(&mut self, decl: DeclId) {
        let Some(LocalSymbol::Class(sym)) = self.local_symbol(decl) else { return };
        if sym.data().supertypes.get().is_some() {
            return;
        }
        let c = match &self.arena.decls[decl.idx()].kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => c.clone(),
            _ => return,
        };
        // The class's type parameters are in scope of their bounds and of the supertypes
        // (`class Z<T : Comparable<T>> : Comparable<Z<T>>`).
        let tps = sym.data().type_parameters.to_vec();
        let _resolving = ResolvingLocalSupertypes::enter(sym);
        let deferred = std::mem::replace(&mut self.defer_type_annotations, true);
        let mut supertypes: SmallVec<[TypeId; 2]> = self.with_type_parameters_of(&tps, |this| {
            this.resolve_local_type_parameter_bounds(&c.type_parameters);
            c.super_types
                .iter()
                .map(|&t| match this.resolve_type_ref_in_body(t) {
                    Some(t) => this.fully_expanded_type(t),
                    None => this.builtin_types().any,
                })
                .collect()
        });
        self.defer_type_annotations = deferred;
        // `breakLoopFor`: a local class is in scope in its own supertype list
        // (`class A : A()`); the refs of a class on a loop become loop errors.
        let mut visited = Vec::new();
        let reaches = supertypes.iter().any(|t| self.supertype_reaches(*t, sym, &mut visited));
        if take_looped(sym) || reaches {
            for (i, &t) in c.super_types.iter().enumerate() {
                let source = self.arena.type_ref(t).source;
                if source.is_real() {
                    self.diagnostics.extend(crate::type_resolver::cone_diag_to_diagnostic(self.r, self.session, self.file.id, source, &crate::type_resolver::ConeDiag::LoopInSupertype));
                }
                supertypes[i] = TypeId::error(ktrs_sema::types::ErrorKind::Other("loop in supertypes".into()));
            }
        }
        if supertypes.is_empty() {
            supertypes.push(self.builtin_types().any);
        }
        let _ = sym.data().supertypes.set(supertypes.into_vec().into_boxed_slice());
        let _ = sym.data().sealed_inheritors.set(Box::new([]));
    }
}

impl BodyResolver {
    /// Whether `target` is `t`'s class or one of its superclasses, superinterfaces or (for
    /// local nested classes) containing classes (`breakLoopFor`). A local class of this body
    /// whose supertypes are not resolved yet (declared later) is resolved first, as upstream's
    /// supertype session computes supertypes on demand; one whose resolution is in progress on
    /// this thread was reached from its own supertypes: a loop.
    fn supertype_reaches(&mut self, t: TypeId, target: ClassSymbol, visited: &mut Vec<ClassSymbol>) -> bool {
        let Some(class) = t.class_id().and_then(|id| self.r.class_like(self.session, id)) else { return false };
        self.class_reaches(class, target, visited)
    }

    fn class_reaches(&mut self, class: ClassSymbol, target: ClassSymbol, visited: &mut Vec<ClassSymbol>) -> bool {
        if class == target {
            return true;
        }
        if visited.contains(&class) || !matches!(class.data().like, ktrs_sema::symbols::ClassLikeKind::Class(_)) {
            return false;
        }
        visited.push(class);
        let local = local_class_decl(class);
        if local.is_some() && class.data().supertypes.get().is_none() {
            if is_resolving_local_supertypes(class) {
                mark_loop_from(class);
                return true;
            }
            match local {
                Some((file, body, decl)) if file == self.file.id && Some(body) == self.body_id && self.local_symbol(decl) == Some(LocalSymbol::Class(class)) => {
                    self.resolve_local_class_supertypes(decl);
                }
                _ => {}
            }
        }
        if local.is_some() {
            if let Some(outer) = class.class_id().outer().and_then(|id| self.r.class_like(self.session, id)) {
                if self.class_reaches(outer, target, visited) {
                    return true;
                }
            }
        }
        let supertypes = self.r.supertypes(class);
        supertypes.iter().any(|st| {
            let st = self.fully_expanded_type(*st);
            self.supertype_reaches(st, target, visited)
        })
    }
}

thread_local! {
    static RESOLVING_LOCAL_SUPERTYPES: std::cell::RefCell<Vec<ClassSymbol>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Marks a local class whose supertypes this thread is resolving (dropped when done).
struct ResolvingLocalSupertypes(ClassSymbol);

impl ResolvingLocalSupertypes {
    fn enter(sym: ClassSymbol) -> ResolvingLocalSupertypes {
        RESOLVING_LOCAL_SUPERTYPES.with(|s| s.borrow_mut().push(sym));
        ResolvingLocalSupertypes(sym)
    }
}

impl Drop for ResolvingLocalSupertypes {
    fn drop(&mut self) {
        RESOLVING_LOCAL_SUPERTYPES.with(|s| {
            let popped = s.borrow_mut().pop();
            assert_eq!(popped, Some(self.0), "unbalanced local supertype resolution");
        });
    }
}

thread_local! {
    /// Local classes found on a supertype loop while their own supertypes were being resolved
    /// (a class resolved on demand reached them again); their refs become loop errors when
    /// their resolution completes.
    static LOOPED_LOCAL_CLASSES: std::cell::RefCell<Vec<ClassSymbol>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `sym`, whose supertypes are being resolved on this thread, was reached again: it and every
/// class resolved on demand since (the path of `breakLoopFor`) are on a loop.
fn mark_loop_from(sym: ClassSymbol) {
    let path: Vec<ClassSymbol> = RESOLVING_LOCAL_SUPERTYPES.with(|s| {
        let s = s.borrow();
        let start = s.iter().position(|c| *c == sym).expect("a class being resolved");
        s[start..].to_vec()
    });
    LOOPED_LOCAL_CLASSES.with(|l| l.borrow_mut().extend(path));
}

/// Whether `sym` was marked by [`mark_loop_from`] (and clears the mark).
fn take_looped(sym: ClassSymbol) -> bool {
    LOOPED_LOCAL_CLASSES.with(|l| {
        let mut l = l.borrow_mut();
        let before = l.len();
        l.retain(|c| *c != sym);
        l.len() != before
    })
}

/// The supertypes of `sym` are being resolved on this thread: a supertype loop through it
/// (reported as CYCLIC_INHERITANCE_HIERARCHY) re-entered it.
pub fn is_resolving_local_supertypes(sym: ClassSymbol) -> bool {
    RESOLVING_LOCAL_SUPERTYPES.with(|s| s.borrow().contains(&sym))
}

/// A local class symbol's declaration in the current body, if it belongs to it.
pub fn local_class_decl(class: ClassSymbol) -> Option<(ktrs_sema::hir::FileId, ktrs_sema::hir::BodyId, DeclId)> {
    match class.data().origin {
        Origin::Local { file, body, decl, .. } => Some((file, body, decl)),
        _ => None,
    }
}

#[allow(unused)]
fn _unused(_: FxHashMap<u32, u32>) {}
