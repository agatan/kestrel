//! TYPES phase: explicit type references of non-local declaration headers.
//!
//! Port of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/resolve/transformers/
//! FirTypeResolveTransformer.kt and TransformUtils.kt (`transformVarargTypeToArrayType`),
//! compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/types/ArrayUtils.kt
//! (`createArrayType`) from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin
//! Programming Language contributors, Apache License 2.0). Modified: translated to Rust; results
//! go to the symbols (`TypeParamData.bounds`, `CallableData.signature`/`return_type`) instead of
//! replacing type refs; implicit return types are left unset. Not ported: the second
//! (topologically sorted) round of bound resolution, needed only for union types; annotation
//! moving between targets (`moveOrDeleteIrrelevantAnnotations`); companion blocks.

use smallvec::SmallVec;

use ktrs_sema::hir::{ClassDecl, DeclId, DeclKind, ExprId, HirFile, Modifiers, ReceiverParameter, TypeRefId, ValueParameterDecl, ValueParameterKind};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{CallableSymbol, ClassLikeKind, ClassSymbol, SessionId, Signature, ValueParam};
use ktrs_sema::types::{ErrorKind, Projection, TypeId, TypeKind, TypeParamId};

use crate::scopes::{self, lookup_super_classes, nested_classifier_scope, supertype_nested_classifier_scope, type_parameter_scope, Scope};
use crate::session::Resolver;
use crate::source_provider::{DeclSymbol, FileSymbols};
use crate::type_resolver::{TypeResolutionConfiguration, TypeResolver};

struct Walker<'a> {
    r: &'a Resolver,
    session: SessionId,
    file: &'a HirFile,
    syms: &'a FileSymbols,
    tr: TypeResolver<'a>,
    /// All current scopes, innermost first.
    scopes: Vec<Scope>,
    /// `staticScopes`: `scopes` without type parameter scopes of outer declarations.
    static_scopes: Vec<Scope>,
    class_stack: Vec<ClassSymbol>,
    /// Resolved annotation classes of the file's annotation calls (for ANNOTATION_ARGUMENTS).
    annotation_classes: rustc_hash::FxHashMap<ExprId, ktrs_sema::name::ClassId>,
    /// The declared bounds of type parameters with cyclic bounds.
    cyclic_bounds: rustc_hash::FxHashMap<TypeParamId, Box<[TypeId]>>,
}

/// Runs the TYPES phase for one file.
pub fn resolve_file(r: &Resolver, session: SessionId, file_idx: u32) {
    let s = r.session(session);
    let file = s.file(file_idx);
    let file_scopes = scopes::file_scopes(r, session, file_idx).scopes.clone();
    let mut w = Walker {
        r,
        session,
        file,
        syms: &s.sources.file_symbols[file_idx as usize],
        tr: TypeResolver::new(r, session, file_idx, true),
        scopes: file_scopes.clone(),
        static_scopes: file_scopes,
        class_stack: Vec::new(),
        annotation_classes: rustc_hash::FxHashMap::default(),
        cyclic_bounds: rustc_hash::FxHashMap::default(),
    };
    for &a in &file.file_annotations {
        w.annotation(a);
    }
    for &d in &file.declarations {
        w.declaration(d);
    }
    let diagnostics = std::mem::take(&mut w.tr.diagnostics);
    r.sink.report_all(diagnostics);
    w.annotation_classes.extend(std::mem::take(&mut w.tr.type_annotation_classes));
    let _ = s.annotation_classes[file_idx as usize].set(std::mem::take(&mut w.annotation_classes));
    let _ = s.cyclic_type_parameter_bounds[file_idx as usize].set(std::mem::take(&mut w.cyclic_bounds));
    let _ = s.aliased_annotation_types[file_idx as usize].set(std::mem::take(&mut w.tr.aliased_annotation_types).into_iter().collect());
}

impl Walker<'_> {
    /// `transformTypeRef`; diagnostics of copies made by the raw builder (fake sources) are
    /// dropped: the original ref reports them.
    fn resolve(&mut self, id: TypeRefId) -> Option<TypeId> {
        let real = self.file.type_ref(id).source.is_real();
        let before = self.tr.diagnostics.len();
        let scopes = std::mem::take(&mut self.scopes);
        let cfg = TypeResolutionConfiguration { scopes: &scopes, containing_classes: &self.class_stack };
        let t = self.tr.resolve_type_ref(cfg, id).map(|t| t.ty);
        self.scopes = scopes;
        if !real {
            self.tr.diagnostics.truncate(before);
        }
        t
    }

    fn annotation(&mut self, a: ExprId) {
        let scopes = std::mem::take(&mut self.scopes);
        let cfg = TypeResolutionConfiguration { scopes: &scopes, containing_classes: &self.class_stack };
        if let Some(c) = self.tr.resolve_annotation_type(cfg, a) {
            self.annotation_classes.insert(a, c);
        }
        self.scopes = scopes;
    }

    fn annotations(&mut self, annotations: &[ExprId]) {
        for &a in annotations {
            self.annotation(a);
        }
    }

    fn type_param_ids(&self, params: &[DeclId]) -> Vec<TypeParamId> {
        params
            .iter()
            .map(|p| match self.syms.get(*p) {
                Some(DeclSymbol::TypeParameter(t)) => t,
                other => panic!("type parameter {p:?} maps to {other:?}"),
            })
            .collect()
    }

    fn callable(&self, d: DeclId) -> CallableSymbol {
        match self.syms.get(d) {
            Some(DeclSymbol::Callable(c)) => c,
            other => panic!("declaration {d:?} maps to {other:?}"),
        }
    }

    /// `withScopeCleanup`.
    fn with_scope_cleanup<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let scopes = self.scopes.clone();
        let static_scopes = self.static_scopes.clone();
        let r = f(self);
        self.scopes = scopes;
        self.static_scopes = static_scopes;
        r
    }

    /// `addTypeParametersScope`.
    fn add_type_parameters_scope(&mut self, params: &[TypeParamId]) {
        if let Some(s) = type_parameter_scope(params) {
            self.scopes.insert(0, s);
        }
    }

    /// `addScopes` (`list` from outer to inner).
    fn add_scopes(&mut self, list: Vec<Scope>) {
        for s in list {
            self.scopes.insert(0, s.clone());
            self.static_scopes.insert(0, s);
        }
    }

    // ---------------------------------------------------------------- declarations

    fn declaration(&mut self, d: DeclId) {
        let decl = self.file.decl(d);
        match &decl.kind {
            DeclKind::Class(c) => self.regular_class(d, c),
            DeclKind::TypeAlias { type_parameters, expanded, .. } => {
                let tps = self.type_param_ids(type_parameters);
                // The annotation types of the expanded type ref (resolved with the expansion in
                // SUPERTYPES) are recorded for the checkers, like those of other type refs.
                let mut annotations = decl.annotations.clone();
                annotations.extend(self.file.type_ref(*expanded).annotations.iter().copied());
                let type_parameters = type_parameters.clone();
                self.with_scope_cleanup(|w| {
                    w.add_type_parameters_scope(&tps);
                    w.resolve_type_parameter_bounds(&type_parameters);
                    w.annotations(&annotations);
                });
            }
            DeclKind::Function(_) => self.function(d),
            DeclKind::Property(_) => self.property(d),
            DeclKind::Constructor(_) => self.constructor(d),
            DeclKind::EnumEntry { return_type, .. } => {
                let rt = *return_type;
                let annotations = decl.annotations.clone();
                let sym = self.callable(d);
                if let Some(t) = self.resolve(rt) {
                    sym.data().return_type.set(t).expect("enum entry type set twice");
                }
                self.annotations(&annotations);
            }
            DeclKind::AnonymousInitializer { .. } | DeclKind::DanglingModifierList { .. } => {
                let annotations = decl.annotations.clone();
                self.annotations(&annotations);
            }
            DeclKind::Field { .. }
            | DeclKind::AnonymousObject(_)
            | DeclKind::BackingField { .. }
            | DeclKind::PropertyAccessor(_)
            | DeclKind::ValueParameter(_)
            | DeclKind::TypeParameter(_)
            | DeclKind::AnonymousFunction(_) => {}
        }
    }

    fn regular_class(&mut self, d: DeclId, c: &ClassDecl) {
        let sym = match self.syms.get(d) {
            Some(DeclSymbol::Class(s)) => s,
            other => panic!("class {d:?} maps to {other:?}"),
        };
        let remove_outer = !self.file.decl(d).modifiers.has(Modifiers::INNER) && !c.is_local;
        let own: Vec<TypeParamId> = self.type_param_ids(&c.type_parameters);
        let annotations = self.file.decl(d).annotations.clone();
        // The annotations of the supertype refs, resolved in SUPERTYPES.
        if let Some(raw) = crate::phases::supertypes::published_raw(self.r, sym) {
            self.annotation_classes.extend(raw.type_annotation_classes.iter().copied());
        }
        self.class_stack.push(sym);
        // `transformClassTypeParameters`.
        self.with_scope_cleanup(|w| {
            if remove_outer {
                w.scopes = w.static_scopes.clone();
            }
            w.add_type_parameters_scope(&own);
            w.resolve_type_parameter_bounds(&c.type_parameters);
        });
        // `resolveClassContent` / `withClassScopes`.
        self.with_scope_cleanup(|w| {
            if remove_outer {
                w.scopes = w.static_scopes.clone();
            }
            w.with_scope_cleanup(|w| {
                w.annotations(&annotations);
            });
            let r = w.r;
            let session = w.session;
            let super_types = lookup_super_classes(r, session, sym, &|k| {
                r.supertypes(k)
                    .iter()
                    .copied()
                    .filter(|t| matches!(t.kind(), TypeKind::Class { .. }))
                    .map(|t| r.fully_expanded_type(session, t, &|a| r.alias_expansion(a)))
                    .collect()
            });
            let mut to_add: Vec<Scope> = Vec::new();
            for (t, _) in super_types.into_iter().rev() {
                to_add.extend(supertype_nested_classifier_scope(r, session, t));
            }
            if let Some(companion) = c.companion.and_then(|cd| match w.syms.get(cd) {
                Some(DeclSymbol::Class(s)) => Some(s),
                _ => None,
            }) {
                to_add.extend(nested_classifier_scope(companion));
            }
            to_add.extend(nested_classifier_scope(sym));
            w.add_scopes(to_add);
            w.add_type_parameters_scope(&own);
            for &m in &c.declarations {
                w.declaration(m);
            }
            for &cp in &c.context_parameters {
                let ty = w.value_parameter_type(cp);
                let _ = ty;
            }
        });
        self.class_stack.pop();
    }

    /// `resolveTypeParameterBounds` (first round) + `unboundCyclesInTypeParametersSupertypes`.
    fn resolve_type_parameter_bounds(&mut self, params: &[DeclId]) {
        let ids = self.type_param_ids(params);
        let mut all: Vec<(TypeParamId, Vec<TypeId>)> = Vec::with_capacity(params.len());
        for (p, id) in params.iter().zip(&ids) {
            let DeclKind::TypeParameter(tp) = &self.file.decl(*p).kind else { unreachable!() };
            let bounds = tp.bounds.clone();
            let annotations = self.file.decl(*p).annotations.clone();
            self.annotations(&annotations);
            let resolved: Vec<TypeId> = bounds.iter().map(|b| self.resolve(*b).expect("explicit bound")).collect();
            all.push((*id, resolved));
        }
        for (id, bounds) in &all {
            let cyclic = has_supertype_path_to_parameter(&all, *id, *id, &mut Vec::new());
            if cyclic {
                self.cyclic_bounds.insert(*id, bounds.clone().into());
            }
            let bounds: Box<[TypeId]> = if cyclic { Box::new([TypeId::error(ErrorKind::Other(format!("Type parameter {} has cyclic bounds", id.name().as_str()).into()))]) } else { bounds.clone().into() };
            id.data().bounds.set(bounds).expect("type parameter bounds resolved twice");
        }
    }

    fn receiver(&mut self, r: &Option<ReceiverParameter>) -> Option<TypeId> {
        let r = r.as_ref()?;
        self.annotations(&r.annotations.clone());
        self.resolve(r.type_ref)
    }

    fn value_parameter_type(&mut self, p: DeclId) -> Option<TypeId> {
        let decl = self.file.decl(p);
        let DeclKind::ValueParameter(vp) = &decl.kind else { panic!("value parameter expected") };
        let annotations = decl.annotations.clone();
        let t = self.resolve(vp.type_ref);
        self.annotations(&annotations);
        t
    }

    /// Value parameters with vararg types mapped to arrays (`transformVarargTypeToArrayType`).
    fn value_parameters(&mut self, params: &[DeclId]) -> SmallVec<[ValueParam; 2]> {
        let mut out = SmallVec::new();
        for &p in params {
            let ty = self.value_parameter_type(p);
            let decl = self.file.decl(p);
            let DeclKind::ValueParameter(vp) = &decl.kind else { unreachable!() };
            let mut param = self.make_value_param(decl.name, vp, ty);
            self.publish_value_parameter_symbol(p, &mut param);
            out.push(param);
        }
        out
    }

    fn make_value_param(&self, name: ktrs_sema::name::Name, vp: &ValueParameterDecl, ty: Option<TypeId>) -> ValueParam {
        let ty = ty.unwrap_or_else(|| TypeId::error(ErrorKind::Other("value parameter without type".into())));
        let (ty, vararg_element) = if vp.is_vararg {
            let element = self.r.fully_expanded_type(self.session, ty, &|a| self.r.alias_expansion(a));
            (create_array_type(Projection::Out(element)), Some(ty))
        } else {
            (ty, None)
        };
        ValueParam {
            name,
            ty,
            vararg_element,
            has_default: vp.default_value.is_some(),
            is_crossinline: vp.is_crossinline,
            is_noinline: vp.is_noinline,
            symbol: None,
        }
    }

    /// Links the parameter to its symbol and stores its type there (`FirValueParameter.returnTypeRef`).
    fn publish_value_parameter_symbol(&self, p: DeclId, param: &mut ValueParam) {
        if let Some(DeclSymbol::Callable(s)) = self.syms.get(p) {
            param.symbol = Some(s);
            let _ = s.data().return_type.set(param.ty);
        }
    }

    fn context_parameters(&mut self, params: &[DeclId]) -> SmallVec<[ValueParam; 0]> {
        let mut out = SmallVec::new();
        for &p in params {
            let ty = self.value_parameter_type(p);
            let decl = self.file.decl(p);
            let DeclKind::ValueParameter(vp) = &decl.kind else { unreachable!() };
            debug_assert!(vp.kind != ValueParameterKind::Regular);
            let mut param = self.make_value_param(decl.name, vp, ty);
            self.publish_value_parameter_symbol(p, &mut param);
            out.push(param);
        }
        out
    }

    fn function(&mut self, d: DeclId) {
        let decl = self.file.decl(d);
        let DeclKind::Function(f) = &decl.kind else { unreachable!() };
        let sym = self.callable(d);
        let tps = self.type_param_ids(&f.type_parameters);
        let annotations = decl.annotations.clone();
        self.with_scope_cleanup(|w| {
            w.add_type_parameters_scope(&tps);
            w.resolve_type_parameter_bounds(&f.type_parameters);
            let return_type = w.resolve(f.return_type);
            let receiver = w.receiver(&f.receiver);
            let context_parameters = w.context_parameters(&f.context_parameters);
            let value_parameters = w.value_parameters(&f.value_parameters);
            w.annotations(&annotations);
            sym.data().signature.set(Signature { receiver, context_parameters, value_parameters }).expect("signature set twice");
            if let Some(t) = return_type {
                sym.data().return_type.set(t).expect("return type set twice");
            }
        });
    }

    fn constructor(&mut self, d: DeclId) {
        let decl = self.file.decl(d);
        let DeclKind::Constructor(c) = &decl.kind else { unreachable!() };
        let sym = self.callable(d);
        let annotations = decl.annotations.clone();
        self.with_scope_cleanup(|w| {
            let context_parameters = w.context_parameters(&c.context_parameters);
            let value_parameters = w.value_parameters(&c.value_parameters);
            let return_type = w.resolve(c.return_type);
            w.annotations(&annotations);
            sym.data().signature.set(Signature { receiver: None, context_parameters, value_parameters }).expect("signature set twice");
            if let Some(t) = return_type {
                sym.data().return_type.set(t).expect("return type set twice");
            }
        });
    }

    fn property(&mut self, d: DeclId) {
        let decl = self.file.decl(d);
        let DeclKind::Property(p) = &decl.kind else { unreachable!() };
        let sym = self.callable(d);
        let tps = self.type_param_ids(&p.type_parameters);
        let annotations = decl.annotations.clone();
        self.with_scope_cleanup(|w| {
            w.add_type_parameters_scope(&tps);
            w.resolve_type_parameter_bounds(&p.type_parameters);
            let mut return_type = w.resolve(p.return_type);
            let receiver = w.receiver(&p.receiver);
            let context_parameters = w.context_parameters(&p.context_parameters);
            let getter_type = p.getter.and_then(|g| w.accessor(g, return_type));
            if let Some(s) = p.setter {
                let _ = w.accessor(s, return_type);
            }
            w.annotations(&annotations);
            // The `@field:` and `@delegate:` annotations are the backing field's.
            if let Some(field) = p.backing_field {
                let field_annotations = w.file.decl(field).annotations.clone();
                w.annotations(&field_annotations);
            }
            // A property from a vararg constructor parameter has the array type.
            if let Some(param) = p.from_parameter {
                if let DeclKind::ValueParameter(vp) = &w.file.decl(param).kind {
                    if vp.is_vararg {
                        return_type = return_type.map(|t| create_array_type(Projection::Out(w.r.fully_expanded_type(w.session, t, &|a| w.r.alias_expansion(a)))));
                    }
                }
            }
            // An explicit backing field (`field: T = ...`) has its own type; without one its type
            // is inferred from its initializer in body resolution (`transformBackingField`).
            let explicit_field_type = p.backing_field.and_then(|f| match &w.file.decl(f).kind {
                DeclKind::BackingField { is_default: false, type_ref, .. } => Some(*type_ref),
                _ => None,
            });
            if let Some(type_ref) = explicit_field_type {
                let field = sym.data().accessors.get().and_then(|a| a.backing_field);
                let is_implicit = matches!(w.file.type_ref(type_ref).kind, ktrs_sema::hir::TypeRefKind::Implicit);
                if let (Some(f), false) = (field, is_implicit) {
                    if let Some(t) = w.resolve(type_ref) {
                        f.data().return_type.set(t).expect("backing field type");
                    }
                }
            }
            if return_type.is_none() && p.initializer.is_none() && p.delegate.is_none() {
                // `PropertyTypeFromGetterReturnType`.
                return_type = getter_type;
            }
            sym.data().signature.set(Signature { receiver, context_parameters, value_parameters: SmallVec::new() }).expect("signature set twice");
            if let Some(t) = return_type {
                sym.data().return_type.set(t).expect("return type set twice");
                if let Some(acc) = sym.data().accessors.get() {
                    if let Some(g) = acc.getter {
                        if g.data().return_type.get().is_none() {
                            g.data().return_type.set(t).expect("getter type");
                        }
                    }
                    if let Some(f) = acc.backing_field.filter(|_| explicit_field_type.is_none()) {
                        if f.data().return_type.get().is_none() {
                            f.data().return_type.set(t).expect("backing field type");
                        }
                    }
                }
            }
        });
    }

    /// Property accessor: explicit return / setter parameter types. Returns the getter's
    /// explicit return type.
    fn accessor(&mut self, a: DeclId, property_type: Option<TypeId>) -> Option<TypeId> {
        let decl = self.file.decl(a);
        let DeclKind::PropertyAccessor(acc) = &decl.kind else { panic!("accessor expected") };
        let annotations = decl.annotations.clone();
        let sym = self.callable(a);
        let own = if self.file.type_ref(acc.return_type).source.is_real() { self.resolve(acc.return_type) } else { None };
        let mut params = SmallVec::new();
        for &vp in &acc.value_parameters {
            let pd = self.file.decl(vp);
            let DeclKind::ValueParameter(v) = &pd.kind else { unreachable!() };
            let t = if self.file.type_ref(v.type_ref).source.is_real() { self.resolve(v.type_ref) } else { property_type };
            let pa = pd.annotations.clone();
            self.annotations(&pa);
            let decl = self.file.decl(vp);
            let DeclKind::ValueParameter(v) = &decl.kind else { unreachable!() };
            let mut param = self.make_value_param(decl.name, v, t);
            if t.is_some() {
                self.publish_value_parameter_symbol(vp, &mut param);
            } else if let Some(DeclSymbol::Callable(s)) = self.syms.get(vp) {
                // The type of `<set-?>` of a property with implicit type is set by body resolution.
                param.symbol = Some(s);
            }
            params.push(param);
        }
        self.annotations(&annotations);
        sym.data().signature.set(Signature { receiver: None, context_parameters: SmallVec::new(), value_parameters: params }).expect("accessor signature set twice");
        // A setter with a declared return type has that type (WRONG_SETTER_RETURN_TYPE is the
        // checkers' business), like `toFirOrUnitType`.
        let rt = if acc.is_getter { own.or(property_type) } else { own.or(Some(standard_types_unit())) };
        if let Some(t) = rt {
            sym.data().return_type.set(t).expect("accessor return type set twice");
        }
        if acc.is_getter { own } else { None }
    }
}

fn standard_types_unit() -> TypeId {
    ktrs_sema::typesystem::type_utils::standard_types().unit
}

/// `hasSupertypePathToParameter`.
fn has_supertype_path_to_parameter(all: &[(TypeParamId, Vec<TypeId>)], current: TypeParamId, target: TypeParamId, visited: &mut Vec<TypeParamId>) -> bool {
    if !visited.is_empty() && current == target {
        return true;
    }
    if visited.contains(&current) {
        return false;
    }
    visited.push(current);
    let Some((_, bounds)) = all.iter().find(|(p, _)| *p == current) else { return false };
    bounds.iter().any(|b| {
        next_type_parameters(*b).into_iter().any(|n| has_supertype_path_to_parameter(all, n, target, visited))
    })
}

fn next_type_parameters(t: TypeId) -> Vec<TypeParamId> {
    match t.kind() {
        TypeKind::TypeParameter { param, .. } => vec![*param],
        TypeKind::DefinitelyNotNull { original } => next_type_parameters(*original),
        _ => Vec::new(),
    }
}

/// `ConeTypeProjection.createArrayType(nullable = false, createPrimitiveArrayTypeIfPossible = true)`.
pub fn create_array_type(p: Projection) -> TypeId {
    let ids = standard_class_ids();
    if let Some(t) = p.type_or_none() {
        let t = t.lower_bound_if_flexible();
        if let TypeKind::Class { class, nullable: false, .. } = t.kind() {
            if let Some(arr) = ids.primitive_array_type_by_element_type.get(class).or_else(|| ids.unsigned_array_type_by_element_type.get(class)) {
                return TypeId::class(*arr, ktrs_sema::types::Args::new(), false);
            }
        }
    }
    TypeId::class(ids.array, smallvec::smallvec![p], false)
}

/// Whether the declared class-like kind can have nested classifiers resolved by the walker.
pub fn is_class(sym: ClassSymbol) -> bool {
    matches!(sym.data().like, ClassLikeKind::Class(_))
}
