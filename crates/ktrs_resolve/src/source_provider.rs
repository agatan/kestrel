//! Symbols for Kotlin source declarations of one session (`FirProviderImpl` +
//! `FirProviderImpl.SymbolProvider` in compiler/fir/providers, Kotlin project, Apache-2.0).
//!
//! Symbols are created for every non-local classifier and callable when the session's files
//! are registered. Their phase-dependent data (supertypes, signatures, status) is filled by the
//! header resolve phases.

use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use ktrs_sema::hir::{DeclId, DeclKind, DeclRef, FileId, HirFile};
use ktrs_sema::name::{CallableId, ClassId, FqName, Name};
use ktrs_sema::symbols::{
    CallableData, CallableKind, CallableSymbol, ClassData, ClassLikeKind, ClassMembers, ClassSymbol, Origin, PropertyAccessors, SessionId,
    TypeParamData, TypeParamOwner,
};
use ktrs_sema::types::TypeParamId;

use crate::providers::{Callables, SymbolProvider};

/// Symbol of a source declaration.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DeclSymbol {
    Class(ClassSymbol),
    Callable(CallableSymbol),
    TypeParameter(TypeParamId),
}

/// Per-file mapping from non-local declarations to their symbols.
pub struct FileSymbols {
    pub decl_symbols: Vec<Option<DeclSymbol>>,
}

impl FileSymbols {
    #[inline]
    pub fn get(&self, decl: DeclId) -> Option<DeclSymbol> {
        self.decl_symbols.get(decl.idx()).copied().flatten()
    }
}

pub struct SourceProvider {
    pub session: SessionId,
    pub files: Vec<Arc<HirFile>>,
    pub file_symbols: Vec<FileSymbols>,
    classes: FxHashMap<ClassId, ClassSymbol>,
    /// `FirNameConflictsTracker.redeclaredClassifiers`: every classifier of a class id that is
    /// declared more than once (the first one, which `classes` has, included).
    redeclared_classifiers: FxHashMap<ClassId, SmallVec<[ClassSymbol; 2]>>,
    top_level: FxHashMap<(FqName, Name), SmallVec<[CallableSymbol; 2]>>,
    packages: FxHashSet<FqName>,
}

impl SourceProvider {
    pub fn new(session: SessionId, files: Vec<Arc<HirFile>>) -> SourceProvider {
        let mut p = SourceProvider {
            session,
            file_symbols: Vec::with_capacity(files.len()),
            files: Vec::new(),
            classes: FxHashMap::default(),
            redeclared_classifiers: FxHashMap::default(),
            top_level: FxHashMap::default(),
            packages: FxHashSet::default(),
        };
        for file in &files {
            let syms = p.register_file(file);
            p.file_symbols.push(syms);
        }
        p.files = files;
        p
    }

    fn register_file(&mut self, file: &HirFile) -> FileSymbols {
        let mut syms = FileSymbols { decl_symbols: vec![None; file.decls.len()] };
        let mut pkg = Some(file.package);
        while let Some(p) = pkg {
            if !self.packages.insert(p) {
                break;
            }
            pkg = p.parent();
        }
        for &d in &file.declarations {
            match &file.decl(d).kind {
                DeclKind::Class(_) | DeclKind::TypeAlias { .. } => {
                    self.register_classifier(file, d, &mut syms);
                }
                DeclKind::Function(_) | DeclKind::Property(_) => {
                    let name = file.decl(d).name;
                    let sym = self.register_callable(file, d, CallableId::top_level(file.package, name), &mut syms);
                    self.top_level.entry((file.package, name)).or_default().push(sym);
                }
                _ => {}
            }
        }
        syms
    }

    /// `FirProviderImpl.recordFile`: the first classifier of a class id is the provider's;
    /// later ones are registered as redeclarations (`registerClassifierRedeclaration`).
    fn register_class_id(&mut self, id: ClassId, sym: ClassSymbol) {
        match self.classes.entry(id) {
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(sym);
            }
            std::collections::hash_map::Entry::Occupied(e) => {
                let all = self.redeclared_classifiers.entry(id).or_default();
                if all.is_empty() {
                    all.push(*e.get());
                }
                all.push(sym);
            }
        }
    }

    /// `nameConflictsTracker.getClassifierRedeclarations(classId)`.
    pub fn classifier_redeclarations(&self, id: ClassId) -> &[ClassSymbol] {
        self.redeclared_classifiers.get(&id).map_or(&[], |v| v.as_slice())
    }

    fn origin(&self, file: FileId, decl: DeclId) -> Origin {
        Origin::Source { session: self.session, file, decl }
    }

    fn alloc_type_params(&self, file: &HirFile, params: &[DeclId], syms: &mut FileSymbols) -> Box<[TypeParamId]> {
        params
            .iter()
            .map(|&tp| {
                let decl = file.decl(tp);
                let (variance, is_reified) = match &decl.kind {
                    DeclKind::TypeParameter(t) => (t.variance, t.is_reified),
                    _ => unreachable!("type parameter list contains {:?}", decl.kind),
                };
                let id = TypeParamId::alloc(TypeParamData {
                    name: decl.name,
                    variance,
                    is_reified,
                    owner: Default::default(),
                    bounds: Default::default(),
                    annotations: Default::default(),
                });
                syms.decl_symbols[tp.idx()] = Some(DeclSymbol::TypeParameter(id));
                id
            })
            .collect()
    }

    fn set_owner(params: &[TypeParamId], owner: TypeParamOwner) {
        for p in params {
            p.data().owner.set(owner).expect("type parameter owner set twice");
        }
    }

    fn register_classifier(&mut self, file: &HirFile, d: DeclId, syms: &mut FileSymbols) -> ClassSymbol {
        let decl = file.decl(d);
        let origin = self.origin(file.id, d);
        let sym = match &decl.kind {
            DeclKind::Class(c) => {
                let mut data = ClassData::new(c.class_id, origin, ClassLikeKind::Class(c.class_kind));
                // FIR: own type parameters followed by `FirOuterClassTypeParameterRef`s of the
                // outer classes (inner classes). Outer classes are registered first.
                let mut tps = self.alloc_type_params(file, &c.type_parameters, syms).into_vec();
                for r in &c.outer_type_parameters {
                    // In the file arena, `Local` and `File` both denote file declarations.
                    let (DeclRef::File(tp) | DeclRef::Local(tp)) = *r;
                    match syms.get(tp) {
                        Some(DeclSymbol::TypeParameter(id)) => tps.push(id),
                        other => unreachable!("outer type parameter {tp:?} resolved to {other:?}"),
                    }
                }
                data.type_parameters = tps.into_boxed_slice();
                data.companion = c.companion.map(|cd| file.decl(cd).name);
                let own = c.type_parameters.len();
                let tps = data.type_parameters[..own].to_vec();
                let sym = ClassSymbol::alloc(data);
                Self::set_owner(&tps, TypeParamOwner::Class(sym));
                syms.decl_symbols[d.idx()] = Some(DeclSymbol::Class(sym));
                // `visitClassifier`: the first declaration of a class id wins (redeclarations are reported by checkers).
                self.register_class_id(c.class_id, sym);
                // Members.
                let mut members = ClassMembers::default();
                for &m in &c.declarations {
                    let md = file.decl(m);
                    match &md.kind {
                        DeclKind::Class(nested) => {
                            self.register_classifier(file, m, syms);
                            members.classifiers.insert(md.name, nested.class_id);
                        }
                        DeclKind::TypeAlias { .. } => {
                            let nested_id = c.class_id.nested(md.name);
                            self.register_classifier_with_id(file, m, nested_id, syms);
                            members.classifiers.insert(md.name, nested_id);
                        }
                        DeclKind::Constructor(_) => {
                            let s = self.register_callable(file, m, CallableId::member(c.class_id, md.name), syms);
                            members.constructors.push(s);
                        }
                        DeclKind::Function(_) | DeclKind::Property(_) => {
                            let s = self.register_callable(file, m, CallableId::member(c.class_id, md.name), syms);
                            members.callables.entry(md.name).or_default().push(s);
                        }
                        DeclKind::EnumEntry { .. } => {
                            let s = self.register_callable(file, m, CallableId::member(c.class_id, md.name), syms);
                            members.enum_entries.push(s);
                            members.callables.entry(md.name).or_default().push(s);
                        }
                        _ => {}
                    }
                }
                sym.data().members.set(members).ok().expect("members set twice");
                sym
            }
            DeclKind::TypeAlias { .. } => {
                let id = ClassId::top_level(file.package, decl.name);
                return self.register_classifier_with_id(file, d, id, syms);
            }
            other => unreachable!("not a classifier: {other:?}"),
        };
        sym
    }

    fn register_classifier_with_id(&mut self, file: &HirFile, d: DeclId, id: ClassId, syms: &mut FileSymbols) -> ClassSymbol {
        let decl = file.decl(d);
        let DeclKind::TypeAlias { type_parameters, outer_type_parameters, .. } = &decl.kind else {
            return self.register_classifier(file, d, syms);
        };
        let mut data = ClassData::new(id, self.origin(file.id, d), ClassLikeKind::TypeAlias);
        let mut all = self.alloc_type_params(file, type_parameters, syms).into_vec();
        let own = all.len();
        for r in outer_type_parameters {
            let (DeclRef::File(tp) | DeclRef::Local(tp)) = *r;
            match syms.get(tp) {
                Some(DeclSymbol::TypeParameter(id)) => all.push(id),
                other => unreachable!("outer type parameter {tp:?} resolved to {other:?}"),
            }
        }
        data.type_parameters = all.into_boxed_slice();
        let tps = data.type_parameters[..own].to_vec();
        let sym = ClassSymbol::alloc(data);
        Self::set_owner(&tps, TypeParamOwner::TypeAlias(sym));
        syms.decl_symbols[d.idx()] = Some(DeclSymbol::Class(sym));
        // `visitClassifier`: the first declaration of a class id wins (redeclarations are reported by checkers).
        self.register_class_id(id, sym);
        sym
    }

    fn register_callable(&mut self, file: &HirFile, d: DeclId, id: CallableId, syms: &mut FileSymbols) -> CallableSymbol {
        let decl = file.decl(d);
        let (kind, tps): (CallableKind, &[DeclId]) = match &decl.kind {
            DeclKind::Function(f) => (CallableKind::Function, &f.type_parameters),
            DeclKind::Property(p) => (CallableKind::Property, &p.type_parameters),
            DeclKind::Constructor(c) => (CallableKind::Constructor, &c.type_parameters),
            DeclKind::EnumEntry { .. } => (CallableKind::EnumEntry, &[]),
            other => unreachable!("not a callable: {other:?}"),
        };
        let mut data = CallableData::new(kind, id, self.origin(file.id, d));
        data.type_parameters = self.alloc_type_params(file, tps, syms);
        let tp_ids = data.type_parameters.clone();
        let accessors = match &decl.kind {
            DeclKind::Property(p) => Some(PropertyAccessors {
                getter: p.getter.map(|g| self.register_accessor(file, g, id, "get", CallableKind::PropertyAccessor, syms)),
                setter: p.setter.map(|s| self.register_accessor(file, s, id, "set", CallableKind::PropertyAccessor, syms)),
                backing_field: p.backing_field.map(|f| self.register_accessor(file, f, id, "", CallableKind::Field, syms)),
            }),
            _ => None,
        };
        let params: Vec<DeclId> = match &decl.kind {
            DeclKind::Function(f) => f.context_parameters.iter().chain(&f.value_parameters).copied().collect(),
            DeclKind::Constructor(c) => c.context_parameters.iter().chain(&c.value_parameters).copied().collect(),
            DeclKind::Property(p) => p.context_parameters.to_vec(),
            _ => Vec::new(),
        };
        self.register_value_parameters(file, &params, syms);
        let sym = CallableSymbol::alloc(data);
        Self::set_owner(&tp_ids, TypeParamOwner::Callable(sym));
        if let Some(a) = accessors {
            sym.data().accessors.set(a).expect("accessors of a fresh symbol");
        }
        syms.decl_symbols[d.idx()] = Some(DeclSymbol::Callable(sym));
        sym
    }

    /// Symbols of value parameters (`FirValueParameterSymbol`): their type is set by the TYPES
    /// phase (`CallableData::return_type`), body resolution refers to them.
    fn register_value_parameters(&mut self, file: &HirFile, params: &[DeclId], syms: &mut FileSymbols) {
        for &p in params {
            let name = file.decl(p).name;
            let sym = CallableSymbol::alloc(CallableData::new(CallableKind::ValueParameter, CallableId::top_level(FqName::ROOT, name), self.origin(file.id, p)));
            syms.decl_symbols[p.idx()] = Some(DeclSymbol::Callable(sym));
        }
    }

    /// Getter/setter (`<get-x>`/`<set-x>`, like deserialized accessors) or backing field (named
    /// as the property) of a property: raw FIR creates their symbols with the property.
    fn register_accessor(&mut self, file: &HirFile, d: DeclId, property: CallableId, prefix: &str, kind: CallableKind, syms: &mut FileSymbols) -> CallableSymbol {
        let name = if prefix.is_empty() { property.name } else { Name::new(&format!("<{prefix}-{}>", property.name.as_str())) };
        if let DeclKind::PropertyAccessor(a) = &file.decl(d).kind {
            let params = a.value_parameters.clone();
            self.register_value_parameters(file, &params, syms);
        }
        let sym = CallableSymbol::alloc(CallableData::new(kind, CallableId { name, ..property }, self.origin(file.id, d)));
        syms.decl_symbols[d.idx()] = Some(DeclSymbol::Callable(sym));
        sym
    }

    pub fn class_count(&self) -> usize {
        self.classes.len()
    }
}

impl SymbolProvider for SourceProvider {
    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        self.classes.get(&id).copied()
    }

    fn top_level_callables(&self, package: FqName, name: Name, out: &mut Callables) {
        if let Some(v) = self.top_level.get(&(package, name)) {
            out.extend(v.iter().copied());
        }
    }

    fn has_package(&self, package: FqName) -> bool {
        self.packages.contains(&package)
    }
}
