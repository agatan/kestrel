//! COMPILER_REQUIRED_ANNOTATIONS, ANNOTATION_ARGUMENTS and CONSTANT_EVALUATION for the headers of
//! source declarations: annotations of non-local classes, type aliases, callables, accessors,
//! enum entries and type parameters are published into the symbols (`annotations`), and the
//! values of `const val`s into `CallableData::constant`.
//!
//! Port of the declaration-header parts of compiler/fir/resolve/src/org/jetbrains/kotlin/fir/
//! resolve/transformers/plugin/FirCompilerRequiredAnnotationsResolveTransformer.kt,
//! .../transformers/body/resolve/FirAnnotationArgumentsResolveTransformer.kt,
//! .../transformers/FirConstantEvaluationTransformer and of compiler/fir/semantics.api/src/org/
//! jetbrains/kotlin/fir/expressions/FirExpressionEvaluator.kt from the Kotlin project (Copyright
//! 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0).
//! Modified: translated to Rust.
//!
//! Annotation classes come from the TYPES phase (`ResolveSession::annotation_classes`). Argument
//! expressions are evaluated directly on the raw HIR by a constant evaluator (the subset of
//! expressions that are valid in annotation arguments and `const val` initializers: literals,
//! string templates, arithmetic on constants, references to `const val`s and enum entries,
//! class literals, arrays and nested annotations), instead of a full body resolution of the
//! arguments; diagnostics on annotation arguments are left to body resolution and checkers.
//! Annotations of a property go to the property unless they target an accessor (`@get:`,
//! `@set:`), which then get them.

use std::cell::RefCell;

use rustc_hash::FxHashSet;
use smallvec::SmallVec;

use ktrs_sema::hir::{AnnotationUseSiteTarget, ArgumentKind, Body, DeclId, DeclKind, ExprId, ExprKind, FileId, HirFile, LiteralKind, LiteralValue, Modifiers, Reference};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::standard::standard_class_ids;
use ktrs_sema::symbols::{AnnotationValue, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, ConstValue, Origin, SessionId};
use ktrs_sema::types::{Args, Projection, TypeId};

use crate::providers::Callables;
use crate::scopes::{file_scopes, ScopeClassifier};
use crate::session::Resolver;
use crate::source_provider::DeclSymbol;

/// Runs the phase for one file (after TYPES, before STATUS).
pub fn resolve_file(r: &Resolver, session: SessionId, file_idx: u32) {
    let s = r.session(session);
    let file = s.file(file_idx);
    let mut w = Walker { e: Evaluator::new(r, session, file_idx, Vec::new()) };
    for &d in &file.declarations {
        w.declaration(file, d);
    }
}

struct Walker<'a> {
    e: Evaluator<'a>,
}

impl Walker<'_> {
    fn symbol(&self, d: DeclId) -> Option<DeclSymbol> {
        self.e.r.session(self.e.session).sources.file_symbols[self.e.file_idx as usize].get(d)
    }

    fn values(&mut self, file: &HirFile, annotations: &[ExprId], accept: impl Fn(Option<AnnotationUseSiteTarget>) -> bool) -> Box<[AnnotationValue]> {
        annotations
            .iter()
            .filter(|a| match &file.expr(**a).kind {
                ExprKind::AnnotationCall { use_site_target, .. } => accept(*use_site_target),
                _ => false,
            })
            .filter_map(|a| self.e.annotation(file, *a))
            .collect()
    }

    fn type_parameters(&mut self, file: &HirFile, params: &[DeclId]) {
        for &p in params {
            let annotations = file.decl(p).annotations.clone();
            let v = self.values(file, &annotations, |_| true);
            if let Some(DeclSymbol::TypeParameter(t)) = self.symbol(p) {
                let _ = t.data().annotations.set(v);
            }
        }
    }

    fn callable(&mut self, file: &HirFile, d: DeclId, accept: impl Fn(Option<AnnotationUseSiteTarget>) -> bool) -> Option<CallableSymbol> {
        let annotations = file.decl(d).annotations.clone();
        let v = self.values(file, &annotations, accept);
        match self.symbol(d) {
            Some(DeclSymbol::Callable(c)) => {
                let _ = c.data().annotations.set(v);
                Some(c)
            }
            _ => None,
        }
    }

    fn declaration(&mut self, file: &HirFile, d: DeclId) {
        let decl = file.decl(d);
        match &decl.kind {
            DeclKind::Class(c) => {
                let annotations = decl.annotations.clone();
                let v = self.values(file, &annotations, |_| true);
                let sym = match self.symbol(d) {
                    Some(DeclSymbol::Class(s)) => s,
                    other => panic!("class {d:?} maps to {other:?}"),
                };
                let _ = sym.data().annotations.set(v);
                self.type_parameters(file, &c.type_parameters);
                self.e.classes.push(sym);
                for &m in &c.declarations {
                    self.declaration(file, m);
                }
                self.e.classes.pop();
            }
            DeclKind::TypeAlias { type_parameters, .. } => {
                let annotations = decl.annotations.clone();
                let v = self.values(file, &annotations, |_| true);
                if let Some(DeclSymbol::Class(s)) = self.symbol(d) {
                    let _ = s.data().annotations.set(v);
                }
                self.type_parameters(file, type_parameters);
            }
            DeclKind::Function(f) => {
                self.callable(file, d, |_| true);
                self.type_parameters(file, &f.type_parameters);
            }
            DeclKind::Constructor(_) => {
                self.callable(file, d, |_| true);
            }
            DeclKind::EnumEntry { .. } => {
                self.callable(file, d, |_| true);
            }
            DeclKind::Property(p) => {
                use AnnotationUseSiteTarget as T;
                let sym = self.callable(file, d, |t| !matches!(t, Some(T::PropertyGetter | T::PropertySetter | T::Field | T::PropertyDelegateField | T::SetterParameter)));
                self.type_parameters(file, &p.type_parameters);
                for (accessor, target) in [(p.getter, T::PropertyGetter), (p.setter, T::PropertySetter)] {
                    let Some(a) = accessor else { continue };
                    let own = file.decl(a).annotations.clone();
                    let mut v: Vec<AnnotationValue> = self.values(file, &own, |_| true).into_vec();
                    let property_annotations = decl.annotations.clone();
                    v.extend(self.values(file, &property_annotations, |t| t == Some(target)).into_vec());
                    if let Some(DeclSymbol::Callable(s)) = self.symbol(a) {
                        let _ = s.data().annotations.set(v.into_boxed_slice());
                    }
                }
                if let Some(s) = sym {
                    if decl.modifiers.has(Modifiers::CONST) {
                        let _ = const_value(self.e.r, s);
                    }
                }
            }
            _ => {}
        }
    }
}

thread_local! {
    /// `const val`s being evaluated on this thread (recursion guard).
    static EVALUATING: RefCell<FxHashSet<CallableSymbol>> = RefCell::new(FxHashSet::default());
}

/// The value of a `const val` (or Java constant): `CallableData::constant`, evaluating the
/// initializer of a source `const val` on demand (CONSTANT_EVALUATION).
pub fn const_value(r: &Resolver, s: CallableSymbol) -> Option<ConstValue> {
    let d = s.data();
    if let Some(c) = d.constant.get() {
        return c.as_deref().cloned();
    }
    let Origin::Source { session, file, decl } = d.origin else { return None };
    if s.kind() != CallableKind::Property {
        return None;
    }
    let (_, file_idx) = r.file_loc(file);
    let hir = r.hir_file(file);
    let decl_data = hir.decl(decl);
    if !decl_data.modifiers.has(Modifiers::CONST) {
        return None;
    }
    let DeclKind::Property(p) = &decl_data.kind else { return None };
    let code = p.initializer?;
    if !EVALUATING.with(|e| e.borrow_mut().insert(s)) {
        return None;
    }
    // Containing classes of the declaration (outermost first).
    let parents = &r.session(session).parents[file_idx as usize];
    let syms = &r.session(session).sources.file_symbols[file_idx as usize];
    let mut classes = Vec::new();
    let mut cur = parents[decl.idx()];
    while let Some(c) = cur {
        if let Some(DeclSymbol::Class(cs)) = syms.get(c) {
            classes.push(cs);
        }
        cur = parents[c.idx()];
    }
    classes.reverse();
    let mut e = Evaluator::new(r, session, file_idx, classes);
    let expected = d.return_type.get().copied();
    let v = e.eval(hir.body(code.body), code.root, expected);
    EVALUATING.with(|e| e.borrow_mut().remove(&s));
    let _ = d.constant.set(v.clone().map(Box::new));
    v
}

/// What a name refers to in an annotation argument.
#[derive(Clone, Copy, Debug)]
enum Target {
    Callable(CallableSymbol),
    Class(ClassSymbol),
    Package(FqName),
}

/// The constant evaluator (`FirExpressionEvaluator` subset) over raw HIR.
struct Evaluator<'a> {
    r: &'a Resolver,
    session: SessionId,
    file_idx: u32,
    /// Containing classes, outermost first.
    classes: Vec<ClassSymbol>,
    scopes: std::sync::Arc<crate::scopes::FileScopes>,
}

impl<'a> Evaluator<'a> {
    fn new(r: &'a Resolver, session: SessionId, file_idx: u32, classes: Vec<ClassSymbol>) -> Evaluator<'a> {
        Evaluator { r, session, file_idx, classes, scopes: file_scopes(r, session, file_idx) }
    }

    fn class(&self, id: ClassId) -> Option<ClassSymbol> {
        self.r.class_like(self.session, id)
    }

    /// An annotation call of the file arena.
    fn annotation(&mut self, file: &HirFile, a: ExprId) -> Option<AnnotationValue> {
        let class_id = *self.r.session(self.session).annotation_classes[self.file_idx as usize].get()?.get(&a)?;
        self.annotation_of(file, a, class_id)
    }

    fn annotation_of(&mut self, file: &HirFile, a: ExprId, class_id: ClassId) -> Option<AnnotationValue> {
        let ExprKind::AnnotationCall { arguments, arguments_body, .. } = &file.expr(a).kind else { return None };
        let body = file.body(*arguments_body);
        let args: Vec<(Option<Name>, bool, ExprId)> = arguments
            .iter()
            .map(|x| match &x.kind {
                ArgumentKind::Named(n) => (Some(*n), false, x.expr),
                ArgumentKind::NamedSpread(n) => (Some(*n), true, x.expr),
                ArgumentKind::Spread => (None, true, x.expr),
                _ => (None, false, x.expr),
            })
            .collect();
        Some(self.annotation_value(class_id, body, &args))
    }

    /// Maps arguments to the primary constructor parameters of the annotation class.
    fn annotation_value(&mut self, class_id: ClassId, body: &Body, args: &[(Option<Name>, bool, ExprId)]) -> AnnotationValue {
        let params: Vec<(Name, TypeId, Option<TypeId>)> = self
            .class(class_id)
            .and_then(crate::java::facade::class_members)
            .and_then(|m| m.constructors.first().copied())
            .and_then(|ctor| ctor.data().signature.get())
            .map(|sig| sig.value_parameters.iter().map(|p| (p.name, p.ty, p.vararg_element)).collect())
            .unwrap_or_default();
        let mut arguments: SmallVec<[(Name, ConstValue); 2]> = SmallVec::new();
        let mut vararg: Option<(Name, Vec<ConstValue>)> = None;
        // Positional arguments fill parameters in order; a vararg parameter takes all following
        // positional arguments.
        let mut position = 0;
        for (name, spread, e) in args {
            let param = match name {
                Some(n) => params.iter().find(|p| p.0 == *n).copied(),
                None => {
                    let p = params.get(position).copied();
                    if p.is_some_and(|p| p.2.is_none()) {
                        position += 1;
                    }
                    p
                }
            };
            let Some((pname, pty, element)) = param else { continue };
            match (element, name, spread) {
                (Some(el), None, false) => {
                    if let Some(v) = self.eval(body, *e, Some(el)) {
                        vararg.get_or_insert_with(|| (pname, Vec::new())).1.push(v);
                    }
                }
                (Some(_), None, true) => {
                    if let Some(ConstValue::Array(vs)) = self.eval(body, *e, Some(pty)) {
                        vararg.get_or_insert_with(|| (pname, Vec::new())).1.extend(vs);
                    }
                }
                (Some(el), Some(_), false) => {
                    // A named vararg argument: a single element or an array.
                    match self.eval(body, *e, Some(el)) {
                        Some(ConstValue::Array(vs)) => arguments.push((pname, ConstValue::Array(vs))),
                        Some(v) => arguments.push((pname, ConstValue::Array(vec![v]))),
                        None => {}
                    }
                }
                _ => {
                    if let Some(v) = self.eval(body, *e, Some(pty)) {
                        arguments.push((pname, v));
                    }
                }
            }
        }
        if let Some((n, vs)) = vararg {
            arguments.push((n, ConstValue::Array(vs)));
        }
        AnnotationValue { class_id, arguments }
    }

    // ---------------------------------------------------------------- name resolution

    fn class_member(&self, c: ClassSymbol, name: Name) -> Option<Target> {
        let members = crate::java::facade::class_members(c)?;
        if let Some(e) = members.enum_entries.iter().find(|e| e.name() == name) {
            return Some(Target::Callable(*e));
        }
        if let Some(v) = members.callables.get(&name).and_then(|v| v.iter().find(|s| matches!(s.kind(), CallableKind::Property | CallableKind::Field | CallableKind::EnumEntry))) {
            return Some(Target::Callable(*v));
        }
        if let Some(v) = members.static_callables.get(&name).and_then(|v| v.iter().find(|s| matches!(s.kind(), CallableKind::Property | CallableKind::Field))) {
            return Some(Target::Callable(*v));
        }
        if let Some(n) = crate::scopes::nested_classifier(self.r, self.session, c, name) {
            return Some(Target::Class(n));
        }
        let companion = c.data().companion.and_then(|n| crate::scopes::nested_classifier(self.r, self.session, c, n))?;
        let cm = companion.data().members.get()?;
        cm.callables.get(&name).and_then(|v| v.iter().find(|s| s.kind() == CallableKind::Property)).map(|s| Target::Callable(*s))
    }

    fn resolve_name(&self, name: Name) -> Option<Target> {
        for c in self.classes.iter().rev() {
            if let Some(t) = self.class_member(*c, name) {
                return Some(t);
            }
        }
        for scope in &self.scopes.scopes {
            let mut found: Option<Target> = None;
            scope.process_callables_by_name(self.r, self.session, None, name, &mut |c, _| {
                if found.is_none() && matches!(c.kind(), CallableKind::Property | CallableKind::Field | CallableKind::EnumEntry) {
                    found = Some(Target::Callable(c));
                }
            });
            if found.is_none() {
                scope.process_classifiers_by_name_with_substitution(self.r, self.session, name, &mut |c, _| {
                    if let (None, ScopeClassifier::Class(c)) = (&found, c) {
                        found = Some(Target::Class(c));
                    }
                });
            }
            if found.is_some() {
                return found;
            }
        }
        let package = FqName::ROOT.child(name);
        self.r.has_package(self.session, package).then_some(Target::Package(package))
    }

    fn resolve_qualified(&self, receiver: Target, name: Name) -> Option<Target> {
        match receiver {
            Target::Class(c) => {
                let c = match c.data().like {
                    ClassLikeKind::TypeAlias => self.r.alias_expansion(c).and_then(|t| t.class_id()).and_then(|id| self.class(id)).unwrap_or(c),
                    _ => c,
                };
                self.class_member(c, name)
            }
            Target::Package(p) => {
                if let Some(c) = self.class(ClassId::top_level(p, name)) {
                    return Some(Target::Class(c));
                }
                let mut out = Callables::new();
                self.r.top_level_callables(self.session, p, name, &mut out);
                if let Some(c) = out.into_iter().find(|c| c.kind() == CallableKind::Property) {
                    return Some(Target::Callable(c));
                }
                let child = p.child(name);
                self.r.has_package(self.session, child).then_some(Target::Package(child))
            }
            Target::Callable(_) => None,
        }
    }

    /// Whether the first scope declaring a callable `name` is a default import of `kotlin`: the
    /// compile-time extensions (`mod`, `floorDiv`, `code`) are constant only as stdlib calls
    /// (`fromKotlinPackage`), not when a declaration of the file or an import shadows them.
    fn resolves_to_stdlib_extension(&self, name: Name) -> bool {
        let kotlin = FqName::parse("kotlin");
        for scope in &self.scopes.scopes {
            let mut found: Option<bool> = None;
            scope.process_callables_by_name(self.r, self.session, None, name, &mut |c, _| {
                if found.is_none() {
                    found = Some(c.data().id.package == kotlin);
                }
            });
            if let Some(from_kotlin) = found {
                return from_kotlin;
            }
        }
        false
    }

    fn target_of(&self, body: &Body, e: ExprId) -> Option<Target> {
        match &body.expr(e).kind {
            ExprKind::QualifiedAccess { callee: Reference::Named { name, .. }, explicit_receiver, .. } => match explicit_receiver {
                None => self.resolve_name(*name),
                Some(r) => {
                    let rt = self.target_of(body, *r)?;
                    self.resolve_qualified(rt, *name)
                }
            },
            // A resolved body (`string_constant`).
            ExprKind::QualifiedAccess { callee: Reference::ResolvedNamed { symbol: ktrs_sema::hir::ResolvedSymbol::Callable(c), .. }, .. } => Some(Target::Callable(*c)),
            _ => None,
        }
    }

    // ---------------------------------------------------------------- evaluation

    fn eval(&mut self, body: &Body, e: ExprId, expected: Option<TypeId>) -> Option<ConstValue> {
        let expected_class = expected.and_then(|t| t.lower_bound_if_flexible().class_id());
        match &body.expr(e).kind {
            ExprKind::Literal { kind, value, .. } => literal(*kind, value, expected_class),
            ExprKind::StringConcatenation { arguments, .. } => {
                let mut s = String::new();
                for a in arguments {
                    s.push_str(&to_string(&self.eval(body, *a, None)?)?);
                }
                Some(ConstValue::String(s.into()))
            }
            ExprKind::QualifiedAccess { callee, explicit_receiver, .. } => match self.target_of(body, e) {
                Some(Target::Callable(c)) if c.kind() == CallableKind::EnumEntry => Some(ConstValue::Enum(c.data().id.class?, c.name())),
                Some(Target::Callable(c)) => {
                    let v = const_value(self.r, c)?;
                    Some(convert(v, expected_class))
                }
                Some(_) => None,
                // `isCompileTimeBuiltinProperty`: `String.length`, `Char.code`.
                None => {
                    let (Reference::Named { name, .. }, Some(r)) = (callee, explicit_receiver) else { return None };
                    match (name.as_str(), self.eval(body, *r, None)?) {
                        ("length", ConstValue::String(s)) => Some(ConstValue::Int(s.encode_utf16().count() as i32)),
                        ("code", ConstValue::Char(c)) if self.resolves_to_stdlib_extension(*name) => Some(ConstValue::Int(c as i32)),
                        _ => None,
                    }
                }
            },
            ExprKind::Comparison { op, compare_to_call } => {
                let ConstValue::Int(sign) = self.eval(body, *compare_to_call, None)? else { return None };
                use ktrs_sema::hir::ComparisonOperator as Op;
                Some(ConstValue::Bool(match op {
                    Op::Lt => sign < 0,
                    Op::LtEq => sign <= 0,
                    Op::Gt => sign > 0,
                    Op::GtEq => sign >= 0,
                }))
            }
            ExprKind::Equality { op, left, right } => {
                use ktrs_sema::hir::EqualityOperator as Op;
                let equal = match op {
                    Op::Eq | Op::NotEq => const_equals(&self.eval(body, *left, None)?, &self.eval(body, *right, None)?)?,
                    Op::Identity | Op::NotIdentity => return None,
                };
                Some(ConstValue::Bool(equal == matches!(op, Op::Eq)))
            }
            ExprKind::BooleanOperator { is_and, left, right } => {
                let (ConstValue::Bool(a), ConstValue::Bool(b)) = (self.eval(body, *left, None)?, self.eval(body, *right, None)?) else { return None };
                Some(ConstValue::Bool(if *is_and { a && b } else { a || b }))
            }
            ExprKind::GetClass { argument } => {
                let Target::Class(c) = self.target_of(body, *argument)? else { return None };
                let args: Args = c.data().type_parameters.iter().map(|_| Projection::Star).collect();
                Some(ConstValue::Class(TypeId::class(c.class_id(), args, false)))
            }
            ExprKind::CollectionLiteral { elements } => {
                let element = expected.and_then(|t| array_element_type(t));
                let mut out = Vec::new();
                for el in elements {
                    out.push(self.eval(body, *el, element)?);
                }
                Some(ConstValue::Array(out))
            }
            ExprKind::Call { callee: Reference::Named { name, .. }, explicit_receiver, arguments, .. } => {
                let n = name.as_str();
                match (explicit_receiver, n) {
                    (None, "arrayOf" | "emptyArray" | "intArrayOf" | "longArrayOf" | "shortArrayOf" | "byteArrayOf" | "charArrayOf" | "booleanArrayOf" | "floatArrayOf" | "doubleArrayOf") => {
                        let element = expected.and_then(|t| array_element_type(t));
                        let mut out = Vec::new();
                        for a in arguments {
                            match self.eval(body, a.expr, if matches!(a.kind, ArgumentKind::Spread) { expected } else { element })? {
                                ConstValue::Array(vs) if matches!(a.kind, ArgumentKind::Spread) => out.extend(vs),
                                v => out.push(v),
                            }
                        }
                        Some(ConstValue::Array(out))
                    }
                    (Some(_), "mod" | "floorDiv") if !self.resolves_to_stdlib_extension(*name) => None,
                    (Some(r), _) if arguments.len() <= 1 => {
                        // Operator calls on constants (`a + b`, `-a`, `a.toLong()` ...).
                        let lhs = self.eval(body, *r, None);
                        match lhs {
                            Some(lhs) => {
                                let rhs = match arguments.first() {
                                    Some(a) => Some(self.eval(body, a.expr, None)?),
                                    None => None,
                                };
                                evaluate_operator(n, lhs, rhs).map(|v| convert(v, expected_class))
                            }
                            None => {
                                // A nested annotation through a qualified class: `pkg.Ann(...)`.
                                let target = self.resolve_qualified(self.target_of(body, *r)?, *name)?;
                                self.nested_annotation(body, target, arguments)
                            }
                        }
                    }
                    (None, _) => {
                        let target = self.resolve_name(*name)?;
                        self.nested_annotation(body, target, arguments)
                    }
                    _ => None,
                }
            }
            ExprKind::Block { statements } if statements.len() == 1 => match statements[0] {
                ktrs_sema::hir::Stmt::Expr(x) => self.eval(body, x, expected),
                _ => None,
            },
            _ => None,
        }
    }

    fn nested_annotation(&mut self, body: &Body, target: Target, arguments: &[ktrs_sema::hir::Argument]) -> Option<ConstValue> {
        let Target::Class(c) = target else { return None };
        if !matches!(c.data().like, ClassLikeKind::Class(ktrs_sema::hir::ClassKind::AnnotationClass)) {
            return None;
        }
        let args: Vec<(Option<Name>, bool, ExprId)> = arguments
            .iter()
            .map(|x| match &x.kind {
                ArgumentKind::Named(n) => (Some(*n), false, x.expr),
                ArgumentKind::NamedSpread(n) => (Some(*n), true, x.expr),
                ArgumentKind::Spread => (None, true, x.expr),
                _ => (None, false, x.expr),
            })
            .collect();
        Some(ConstValue::Annotation(Box::new(self.annotation_value(c.class_id(), body, &args))))
    }
}

fn array_element_type(t: TypeId) -> Option<TypeId> {
    let ids = standard_class_ids();
    let class = t.lower_bound_if_flexible().class_id()?;
    if class == ids.array {
        return t.type_arguments().first().and_then(|p| p.type_or_none());
    }
    let primitive = match class.short_name().as_str() {
        "IntArray" => ids.int,
        "LongArray" => ids.long,
        "ShortArray" => ids.short,
        "ByteArray" => ids.byte,
        "CharArray" => ids.char,
        "BooleanArray" => ids.boolean,
        "FloatArray" => ids.float,
        "DoubleArray" => ids.double,
        _ => return None,
    };
    Some(TypeId::class(primitive, Args::new(), false))
}

pub(crate) fn literal(kind: LiteralKind, value: &LiteralValue, expected: Option<ClassId>) -> Option<ConstValue> {
    let ids = standard_class_ids();
    Some(match (kind, value) {
        (LiteralKind::Null, _) => ConstValue::Null,
        (LiteralKind::Boolean, LiteralValue::Bool(b)) => ConstValue::Bool(*b),
        (LiteralKind::Char, LiteralValue::Char(c)) => ConstValue::Char(*c as u16),
        (LiteralKind::String, LiteralValue::String(s)) => ConstValue::String(s.clone()),
        (LiteralKind::Float, LiteralValue::Float(f)) => ConstValue::Float(*f),
        (LiteralKind::Double, LiteralValue::Double(d)) => match expected {
            Some(c) if c == ids.float => ConstValue::Float(*d as f32),
            _ => ConstValue::Double(*d),
        },
        (LiteralKind::Long, LiteralValue::Integer(v)) => ConstValue::Long(*v),
        (LiteralKind::Byte, LiteralValue::Integer(v)) => ConstValue::Byte(*v as i8),
        (LiteralKind::Short, LiteralValue::Integer(v)) => ConstValue::Short(*v as i16),
        (LiteralKind::Int, LiteralValue::Integer(v)) => ConstValue::Int(*v as i32),
        (LiteralKind::IntegerLiteral, LiteralValue::Integer(v)) => convert(if i32::try_from(*v).is_ok() { ConstValue::Int(*v as i32) } else { ConstValue::Long(*v) }, expected),
        (LiteralKind::UnsignedInt | LiteralKind::UnsignedIntegerLiteral, LiteralValue::Integer(v)) => match expected {
            Some(c) if c == ids.ulong => ConstValue::ULong(*v as u64),
            Some(c) if c == ids.ushort => ConstValue::UShort(*v as u16),
            Some(c) if c == ids.ubyte => ConstValue::UByte(*v as u8),
            _ if u32::try_from(*v).is_ok() => ConstValue::UInt(*v as u32),
            _ => ConstValue::ULong(*v as u64),
        },
        (LiteralKind::UnsignedLong, LiteralValue::Integer(v)) => ConstValue::ULong(*v as u64),
        (LiteralKind::UnsignedByte, LiteralValue::Integer(v)) => ConstValue::UByte(*v as u8),
        (LiteralKind::UnsignedShort, LiteralValue::Integer(v)) => ConstValue::UShort(*v as u16),
        _ => return None,
    })
}

/// Integer conversion to the expected type (integer literal approximation).
pub(crate) fn convert(v: ConstValue, expected: Option<ClassId>) -> ConstValue {
    let ids = standard_class_ids();
    let Some(e) = expected else { return v };
    let int = match v {
        ConstValue::Int(i) => i as i64,
        ConstValue::Long(l) if e != ids.long => l,
        _ => return v,
    };
    if e == ids.long {
        ConstValue::Long(int)
    } else if e == ids.short {
        ConstValue::Short(int as i16)
    } else if e == ids.byte {
        ConstValue::Byte(int as i8)
    } else if e == ids.double {
        ConstValue::Double(int as f64)
    } else if e == ids.float {
        ConstValue::Float(int as f32)
    } else {
        v
    }
}

pub(crate) fn to_string(v: &ConstValue) -> Option<String> {
    Some(match v {
        ConstValue::String(s) => s.to_string(),
        ConstValue::Int(i) => i.to_string(),
        ConstValue::Long(i) => i.to_string(),
        ConstValue::Short(i) => i.to_string(),
        ConstValue::Byte(i) => i.to_string(),
        ConstValue::Bool(b) => b.to_string(),
        ConstValue::Char(c) => char::from_u32(*c as u32)?.to_string(),
        ConstValue::Double(d) => format_double(*d),
        ConstValue::Float(f) => format_double(*f as f64),
        ConstValue::UInt(u) => u.to_string(),
        ConstValue::ULong(u) => u.to_string(),
        ConstValue::Null => "null".into(),
        _ => return None,
    })
}

fn format_double(d: f64) -> String {
    if d.fract() == 0.0 && d.is_finite() {
        format!("{d:.1}")
    } else {
        d.to_string()
    }
}

/// `FirExpressionEvaluator.visitEqualityOperatorCall` (`==` / `!=`): operands of the constant
/// types (primitives and `String`, unsigned types only with IntrinsicConstEvaluation, a 2.5
/// feature); values compare as boxed values do (`Double.equals`).
pub(crate) fn const_equals(a: &ConstValue, b: &ConstValue) -> Option<bool> {
    use ConstValue as C;
    Some(match (a, b) {
        (C::Double(x), C::Double(y)) => (x.is_nan() && y.is_nan()) || x.to_bits() == y.to_bits(),
        (C::Float(x), C::Float(y)) => (x.is_nan() && y.is_nan()) || x.to_bits() == y.to_bits(),
        (C::Bool(_) | C::Char(_) | C::Byte(_) | C::Short(_) | C::Int(_) | C::Long(_) | C::String(_), _) => a == b,
        _ => return None,
    })
}

/// A primitive number as evaluated by `evaluateBinary`: integers widen to `Int` or `Long`,
/// floating-point values to `Float` or `Double`.
#[derive(Clone, Copy)]
enum Num {
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
}

impl Num {
    fn of(v: &ConstValue) -> Option<Num> {
        Some(match *v {
            ConstValue::Byte(x) => Num::Int(x as i32),
            ConstValue::Short(x) => Num::Int(x as i32),
            ConstValue::Int(x) => Num::Int(x),
            ConstValue::Long(x) => Num::Long(x),
            ConstValue::Float(x) => Num::Float(x),
            ConstValue::Double(x) => Num::Double(x),
            _ => return None,
        })
    }
    fn rank(self) -> u8 {
        match self {
            Num::Int(_) => 0,
            Num::Long(_) => 1,
            Num::Float(_) => 2,
            Num::Double(_) => 3,
        }
    }
    fn as_i64(self) -> i64 {
        match self {
            Num::Int(x) => x as i64,
            Num::Long(x) => x,
            Num::Float(x) => x as i64,
            Num::Double(x) => x as i64,
        }
    }
    fn as_f64(self) -> f64 {
        match self {
            Num::Int(x) => x as f64,
            Num::Long(x) => x as f64,
            Num::Float(x) => x as f64,
            Num::Double(x) => x,
        }
    }
}

/// `FirExpressionEvaluator` for builtin calls on constants (`isCompileTimeBuiltinCall` without
/// IntrinsicConstEvaluation): arithmetic, bitwise and unary operators, `compareTo`,
/// `floorDiv`/`mod`, number conversions, `toString`, `String.get` and `String.plus`.
pub(crate) fn evaluate_operator(name: &str, lhs: ConstValue, rhs: Option<ConstValue>) -> Option<ConstValue> {
    use ConstValue as C;
    match (name, &lhs, &rhs) {
        ("toString", v, None) => return to_string(v).map(|s| C::String(s.into())),
        ("plus", C::String(a), Some(b)) => return Some(C::String(format!("{a}{}", to_string(b)?).into())),
        ("get", C::String(a), Some(C::Int(i))) => return a.encode_utf16().nth(usize::try_from(*i).ok()?).map(C::Char),
        ("compareTo", C::String(a), Some(C::String(b))) => return Some(C::Int(sign(a.encode_utf16().cmp(b.encode_utf16())))),
        ("compareTo", C::Char(a), Some(C::Char(b))) => return Some(C::Int(sign(a.cmp(b)))),
        ("compareTo", C::Bool(a), Some(C::Bool(b))) => return Some(C::Int(sign(a.cmp(b)))),
        ("plus", C::Char(a), Some(C::Int(b))) => return Some(C::Char((*a as i32).wrapping_add(*b) as u16)),
        ("minus", C::Char(a), Some(C::Int(b))) => return Some(C::Char((*a as i32).wrapping_sub(*b) as u16)),
        ("minus", C::Char(a), Some(C::Char(b))) => return Some(C::Int(*a as i32 - *b as i32)),
        ("not", C::Bool(a), None) => return Some(C::Bool(!a)),
        ("and", C::Bool(a), Some(C::Bool(b))) => return Some(C::Bool(*a && *b)),
        ("or", C::Bool(a), Some(C::Bool(b))) => return Some(C::Bool(*a || *b)),
        ("xor", C::Bool(a), Some(C::Bool(b))) => return Some(C::Bool(a != b)),
        _ => {}
    }
    if let Some(v) = number_conversion(name, &lhs) {
        return Some(v);
    }
    let a = Num::of(&lhs)?;
    let Some(rhs) = rhs else {
        return match (name, a) {
            ("unaryPlus", _) => Some(match a {
                Num::Int(x) => C::Int(x),
                _ => lhs,
            }),
            ("unaryMinus", Num::Int(x)) => Some(C::Int(x.wrapping_neg())),
            ("unaryMinus", Num::Long(x)) => Some(C::Long(x.wrapping_neg())),
            ("unaryMinus", Num::Float(x)) => Some(C::Float(-x)),
            ("unaryMinus", Num::Double(x)) => Some(C::Double(-x)),
            ("inv", Num::Int(x)) if matches!(lhs, C::Int(_)) => Some(C::Int(!x)),
            ("inv", Num::Long(x)) => Some(C::Long(!x)),
            _ => None,
        };
    };
    let b = Num::of(&rhs)?;
    if name == "compareTo" {
        return Some(C::Int(if a.rank() >= 2 || b.rank() >= 2 {
            match a.as_f64().partial_cmp(&b.as_f64()) {
                Some(o) => sign(o),
                // `Double.compareTo`: NaN is greater than everything.
                None => sign(a.as_f64().is_nan().cmp(&b.as_f64().is_nan())),
            }
        } else {
            sign(a.as_i64().cmp(&b.as_i64()))
        }));
    }
    // Shifts and bitwise operators are members of `Int` and `Long` only.
    if matches!(name, "shl" | "shr" | "ushr" | "and" | "or" | "xor") {
        return match (&lhs, &rhs) {
            (C::Int(x), C::Int(y)) => int_op(name, *x as i64, *y as i64).map(|v| C::Int(v as i32)),
            (C::Long(x), C::Int(y)) if matches!(name, "shl" | "shr" | "ushr") => long_op(name, *x, *y as i64).map(C::Long),
            (C::Long(x), C::Long(y)) if !matches!(name, "shl" | "shr" | "ushr") => long_op(name, *x, *y).map(C::Long),
            _ => None,
        };
    }
    match a.rank().max(b.rank()) {
        0 => int_op(name, a.as_i64(), b.as_i64()).map(|v| C::Int(v as i32)),
        1 => long_op(name, a.as_i64(), b.as_i64()).map(C::Long),
        2 => float_op(name, a.as_f64() as f32, b.as_f64() as f32).map(C::Float),
        _ => double_op(name, a.as_f64(), b.as_f64()).map(C::Double),
    }
}

fn sign(o: std::cmp::Ordering) -> i32 {
    o as i32
}

/// `OperatorNameConventions.NUMBER_CONVERSIONS` of numbers and `Char`.
fn number_conversion(name: &str, v: &ConstValue) -> Option<ConstValue> {
    use ConstValue as C;
    let n = match v {
        C::Char(c) => Num::Int(*c as i32),
        _ => Num::of(v)?,
    };
    // Floating-point values convert to the smaller integer types through `Int`.
    let int = || match n {
        Num::Float(_) | Num::Double(_) => n.as_f64() as i32,
        _ => n.as_i64() as i32,
    };
    Some(match name {
        "toByte" => C::Byte(int() as i8),
        "toShort" => C::Short(int() as i16),
        "toChar" => C::Char(int() as u16),
        "toInt" => C::Int(int()),
        "toLong" => C::Long(match n {
            Num::Float(_) | Num::Double(_) => n.as_f64() as i64,
            _ => n.as_i64(),
        }),
        "toFloat" => C::Float(match n {
            Num::Double(d) => d as f32,
            Num::Float(f) => f,
            _ => n.as_i64() as f32,
        }),
        "toDouble" => C::Double(match n {
            Num::Float(f) => f as f64,
            Num::Double(d) => d,
            _ => n.as_i64() as f64,
        }),
        _ => return None,
    })
}

fn int_op(op: &str, a: i64, b: i64) -> Option<i64> {
    let (a, b) = (a as i32, b as i32);
    Some(match op {
        "plus" => a.wrapping_add(b),
        "minus" => a.wrapping_sub(b),
        "times" => a.wrapping_mul(b),
        "div" if b != 0 => a.wrapping_div(b),
        "rem" if b != 0 => a.wrapping_rem(b),
        "floorDiv" if b != 0 => a.wrapping_div(b) - i32::from((a % b != 0) && ((a < 0) != (b < 0))),
        "mod" if b != 0 => {
            let r = a.wrapping_rem(b);
            if r != 0 && ((r < 0) != (b < 0)) { r + b } else { r }
        }
        "shl" => a.wrapping_shl(b as u32),
        "shr" => a.wrapping_shr(b as u32),
        "ushr" => ((a as u32).wrapping_shr(b as u32)) as i32,
        "and" => a & b,
        "or" => a | b,
        "xor" => a ^ b,
        _ => return None,
    } as i64)
}

fn long_op(op: &str, a: i64, b: i64) -> Option<i64> {
    Some(match op {
        "plus" => a.wrapping_add(b),
        "minus" => a.wrapping_sub(b),
        "times" => a.wrapping_mul(b),
        "div" if b != 0 => a.wrapping_div(b),
        "rem" if b != 0 => a.wrapping_rem(b),
        "floorDiv" if b != 0 => a.wrapping_div(b) - i64::from((a % b != 0) && ((a < 0) != (b < 0))),
        "mod" if b != 0 => {
            let r = a.wrapping_rem(b);
            if r != 0 && ((r < 0) != (b < 0)) { r + b } else { r }
        }
        "shl" => a.wrapping_shl(b as u32),
        "shr" => a.wrapping_shr(b as u32),
        "ushr" => ((a as u64).wrapping_shr(b as u32)) as i64,
        "and" => a & b,
        "or" => a | b,
        "xor" => a ^ b,
        _ => return None,
    })
}

fn float_op(op: &str, a: f32, b: f32) -> Option<f32> {
    Some(match op {
        "plus" => a + b,
        "minus" => a - b,
        "times" => a * b,
        "div" => a / b,
        "rem" => a % b,
        _ => return None,
    })
}

fn double_op(op: &str, a: f64, b: f64) -> Option<f64> {
    Some(match op {
        "plus" => a + b,
        "minus" => a - b,
        "times" => a * b,
        "div" => a / b,
        "rem" => a % b,
        _ => return None,
    })
}

/// Evaluates one source annotation for binary-header emission, preserving its raw use-site target.
/// Header emission calls this for annotations (e.g. value parameters/fields) not stored on symbols.
pub(crate) fn header_annotation_value(r: &Resolver, symbol: CallableSymbol, annotation: ExprId) -> Option<AnnotationValue> {
    let Origin::Source { session, file, decl } = symbol.data().origin else { return None };
    let (_, file_idx) = r.file_loc(file);
    let classes = header_containing_classes(r, session, file_idx, decl);
    let mut evaluator = Evaluator::new(r, session, file_idx, classes.clone());
    if let Some(value) = evaluator.annotation(r.hir_file(file), annotation) {
        return Some(value);
    }
    // TYPES does not resolve annotations the raw builder moved onto default backing fields
    // (`@field:`); resolve their class here, in the file's scopes.
    let scopes = file_scopes(r, session, file_idx).scopes.clone();
    let mut tr = crate::type_resolver::TypeResolver::new(r, session, file_idx, true);
    let cfg = crate::type_resolver::TypeResolutionConfiguration { scopes: &scopes, containing_classes: &classes };
    let class_id = tr.resolve_annotation_type(cfg, annotation)?;
    evaluator.annotation_of(r.hir_file(file), annotation, class_id)
}

/// Evaluates a file annotation (`@file:JvmName(...)`) for binary-header emission.
pub(crate) fn header_file_annotation_value(r: &Resolver, file: FileId, annotation: ExprId) -> Option<AnnotationValue> {
    let (session, file_idx) = r.file_loc(file);
    Evaluator::new(r, session, file_idx, Vec::new()).annotation(r.hir_file(file), annotation)
}

thread_local! {
    /// Classes whose `@Deprecated` annotations are being resolved early on this thread
    /// (recursion guard: a source class named `Deprecated` annotated with `@Deprecated`).
    static EARLY_DEPRECATIONS: RefCell<FxHashSet<ClassSymbol>> = RefCell::new(FxHashSet::default());
}

/// The `@kotlin.Deprecated` annotations of a non-local source class or type alias before this
/// phase published its annotations (SUPERTYPES, TYPES). Upstream resolves `@Deprecated` and its
/// arguments in COMPILER_REQUIRED_ANNOTATIONS, before SUPERTYPES
/// (`FirCompilerRequiredAnnotationsResolveTransformer`: annotations whose short name is a
/// compiler-required annotation's, `FirEnumAnnotationArgumentsTransformer` for `level`), so
/// the type resolution of later phases already sees the deprecation (`isDeprecationLevelHidden`
/// in `FirTypeCandidateCollector`).
pub(crate) fn early_deprecations(r: &Resolver, sym: ClassSymbol) -> Box<[AnnotationValue]> {
    let Origin::Source { session, file, decl } = sym.data().origin else { return Box::default() };
    let hir = r.hir_file(file);
    let deprecated = standard_class_ids().annotations.deprecated;
    let annotations: SmallVec<[ExprId; 2]> = hir
        .decl(decl)
        .annotations
        .iter()
        .copied()
        .filter(|&a| matches!(&hir.expr(a).kind, ExprKind::AnnotationCall { callee, .. } if *callee == deprecated.short_name()))
        .collect();
    if annotations.is_empty() || !EARLY_DEPRECATIONS.with(|e| e.borrow_mut().insert(sym)) {
        return Box::default();
    }
    let (_, file_idx) = r.file_loc(file);
    let classes = header_containing_classes(r, session, file_idx, decl);
    let scopes = file_scopes(r, session, file_idx).scopes.clone();
    let mut tr = crate::type_resolver::TypeResolver::new(r, session, file_idx, true);
    let cfg = crate::type_resolver::TypeResolutionConfiguration { scopes: &scopes, containing_classes: &classes };
    let mut evaluator = Evaluator::new(r, session, file_idx, classes.clone());
    let values = annotations
        .into_iter()
        .filter(|&a| tr.resolve_annotation_type(cfg, a) == Some(deprecated))
        .filter_map(|a| evaluator.annotation_of(hir, a, deprecated))
        .collect();
    EARLY_DEPRECATIONS.with(|e| e.borrow_mut().remove(&sym));
    values
}

/// Evaluates an annotation parameter default using the same constant evaluator as annotations.
pub(crate) fn header_constant_value(r: &Resolver, symbol: CallableSymbol, code: ktrs_sema::hir::Code, expected: TypeId) -> Option<ConstValue> {
    let Origin::Source { session, file, decl } = symbol.data().origin else { return None };
    let (_, file_idx) = r.file_loc(file);
    let classes = header_containing_classes(r, session, file_idx, decl);
    Evaluator::new(r, session, file_idx, classes).eval(r.hir_file(file).body(code.body), code.root, Some(expected))
}

/// The string value of a constant expression of a file (an element of `@Suppress(names)`), as the
/// constant evaluation phase leaves it in an annotation argument.
pub(crate) fn string_constant(r: &Resolver, session: SessionId, file_idx: u32, body: &Body, e: ExprId) -> Option<String> {
    match Evaluator::new(r, session, file_idx, Vec::new()).eval(body, e, None)? {
        ConstValue::String(s) => Some(s.to_string()),
        _ => None,
    }
}

fn header_containing_classes(r: &Resolver, session: SessionId, file_idx: u32, decl: DeclId) -> Vec<ClassSymbol> {
    let source = r.session(session);
    let parents = &source.parents[file_idx as usize];
    let symbols = &source.sources.file_symbols[file_idx as usize];
    let mut classes = Vec::new();
    let mut current = parents[decl.idx()];
    while let Some(parent) = current {
        if let Some(DeclSymbol::Class(class)) = symbols.get(parent) { classes.push(class); }
        current = parents[parent.idx()];
    }
    classes.reverse();
    classes
}
