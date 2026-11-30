//! Type system scripts (`ktrs-oracle sema <file>`): a class hierarchy, type parameters and
//! aliases, then queries against `ktrs_sema::typesystem`, one output line per query. The Go
//! side (`go/internal/oracle/semascript.go`) runs the same scripts; outputs must match.
//!
//! Lines:
//! - `class <id> <class|interface|enum|object|annotation> <final|open|abstract|sealed> <P>... : <type>...`
//!   (`P` names a declared `param`)
//! - `param <name> <inv|in|out>`; `bounds <name> : <type>...`; `alias <id> = <type>`
//! - `let <var> = <query>` (a query returning a type); `q <query>`
//!
//! Types: `a/b/C<arg, ...>` with args `*`, `in T`, `out T`, `T`; `#P` (type parameter),
//! `ft(L, U)`, `dnn(T)`, `ilt(<i64>)`, `$v` (a `let` variable), `$v[i]` (its i-th argument);
//! a trailing `?` marks nullable.

use std::collections::HashMap;
use std::sync::OnceLock;

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{ClassLikeKind, Status, TypeParamData};
use ktrs_sema::types::{Args, CaptureStatus, Projection, TypeId, TypeKind, TypeParamId, Variance};
use ktrs_sema::typesystem::approximator::{ConeTypeApproximator, TypeApproximatorConfiguration as Conf};
use ktrs_sema::typesystem::checker::AbstractTypeChecker;
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::type_utils::standard_types;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, TypeContext, TypeEnv};

struct Entry {
    info: ClassInfo,
    params: &'static [TypeParamId],
    supertypes: &'static [TypeId],
}

#[derive(Default)]
struct Env {
    /// `language <major>.<minor>`: the features enabled by default for that version (all
    /// features otherwise).
    language: Option<ktrs_sema::typesystem::LanguageVersion>,
    classes: HashMap<ClassId, Entry>,
    aliases: HashMap<ClassId, TypeId>,
    cache: CorrespondingSupertypesCache,
}

impl TypeEnv for Env {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.classes.get(&class).map(|e| e.info).or_else(|| {
            self.aliases.get(&class).map(|_| ClassInfo { like: ClassLikeKind::TypeAlias, status: Status { visibility: Visibility::Public, modality: Modality::Final, flags: 0 } })
        })
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.classes.get(&class).map(|e| e.params).unwrap_or(&[])
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        if let Some(e) = self.classes.get(&class) {
            return Some(e.supertypes);
        }
        self.aliases.get(&class).map(|t| &*Box::leak(Box::new([*t])) as &[TypeId])
    }
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        let TypeKind::Class { class, nullable, .. } = ty.kind() else { return None };
        let e = *self.aliases.get(class)?;
        Some(if *nullable { e.with_marked_nullable(true) } else { e })
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        param.data().bounds.get().map(|b| &b[..]).unwrap_or_else(|| std::slice::from_ref(&standard_types().nullable_any))
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.language.is_none_or(|v| feature.is_enabled_by_default(v))
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        &self.cache
    }
}

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.s.len() && self.s[self.pos] == b' ' {
            self.pos += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.skip_ws();
        if self.pos < self.s.len() && self.s[self.pos] == c {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn word(&mut self) -> &'a str {
        self.skip_ws();
        let start = self.pos;
        while self.pos < self.s.len() && !b" <>,()?[]:=".contains(&self.s[self.pos]) {
            self.pos += 1;
        }
        std::str::from_utf8(&self.s[start..self.pos]).unwrap()
    }
    fn at_end(&mut self) -> bool {
        self.skip_ws();
        self.pos >= self.s.len()
    }
}

struct Script {
    env: &'static Env,
    params: HashMap<String, TypeParamId>,
    vars: HashMap<String, TypeId>,
}

impl Script {
    fn ty(&self, p: &mut Parser) -> Result<TypeId, String> {
        let t = self.prim(p)?;
        if p.eat(b'?') {
            return Ok(t.with_marked_nullable(true));
        }
        Ok(t)
    }

    fn prim(&self, p: &mut Parser) -> Result<TypeId, String> {
        p.skip_ws();
        if p.eat(b'#') {
            let n = p.word();
            return Ok(TypeId::type_parameter(*self.params.get(n).ok_or(format!("unknown param {n}"))?, false));
        }
        if p.eat(b'$') {
            let n = p.word();
            let v = *self.vars.get(n).ok_or(format!("unknown var {n}"))?;
            if p.eat(b'[') {
                let i: usize = p.word().parse().map_err(|e| format!("{e}"))?;
                p.eat(b']');
                return v.type_arguments().get(i).and_then(|a| a.type_or_none()).ok_or_else(|| "no such argument".to_string());
            }
            return Ok(v);
        }
        let w = p.word();
        match w {
            "ft" => {
                p.eat(b'(');
                let l = self.ty(p)?;
                p.eat(b',');
                let u = self.ty(p)?;
                p.eat(b')');
                Ok(TypeId::flexible(l, u))
            }
            "dnn" => {
                p.eat(b'(');
                let t = self.ty(p)?;
                p.eat(b')');
                Ok(TypeId::definitely_not_null(t))
            }
            "ilt" => {
                p.eat(b'(');
                let v: i64 = p.word().parse().map_err(|e| format!("{e}"))?;
                p.eat(b')');
                Ok(ktrs_sema::typesystem::integer_literals::create_constant(v, false, |_| true))
            }
            _ => {
                let mut args = Args::new();
                if p.eat(b'<') {
                    loop {
                        p.skip_ws();
                        let a = if p.eat(b'*') {
                            Projection::Star
                        } else {
                            let save = p.pos;
                            match p.word() {
                                "in" => Projection::In(self.ty(p)?),
                                "out" => Projection::Out(self.ty(p)?),
                                _ => {
                                    p.pos = save;
                                    Projection::Invariant(self.ty(p)?)
                                }
                            }
                        };
                        args.push(a);
                        if !p.eat(b',') {
                            break;
                        }
                    }
                    p.eat(b'>');
                }
                Ok(TypeId::class(ClassId::from_string(w), args, false))
            }
        }
    }

    fn types(&self, p: &mut Parser) -> Result<Vec<TypeId>, String> {
        let mut v = Vec::new();
        while !p.at_end() {
            v.push(self.ty(p)?);
        }
        Ok(v)
    }

    fn conf(name: &str) -> Result<Conf, String> {
        Ok(match name {
            "local" => Conf::LocalDeclaration,
            "public_save" => Conf::SAVE_ANONYMOUS_TYPES,
            "public_anon" => Conf::APPROXIMATE_ANONYMOUS_TYPES,
            "public_local_anon" => Conf::APPROXIMATE_LOCAL_AND_ANONYMOUS_TYPES,
            "incorporation" => Conf::IncorporationConfiguration,
            "stub_incorporation" => Conf::StubTypesAwareIncorporation,
            "subtype_captured" => Conf::SubtypeCapturedTypesApproximation,
            "internal" => Conf::InternalTypesApproximation,
            "final" => Conf::FinalApproximationAfterResolutionAndInference,
            "intermediate" => Conf::IntermediateApproximationToSupertypeAfterCompletionInK2,
            "type_argument" => Conf::TypeArgumentApproximationAfterCompletionInK2,
            "backend" => Conf::FrontendToBackendTypesApproximation,
            _ => return Err(format!("unknown configuration {name}")),
        })
    }

    /// A query: `Ok(text)` for output, the type for `let`.
    fn query(&self, p: &mut Parser) -> Result<(String, Option<TypeId>), String> {
        let c = TypeContext::new(self.env);
        let r = |t: TypeId| (format!("{t:?}"), Some(t));
        let opt = |t: Option<TypeId>| match t {
            Some(t) => r(t),
            None => ("none".to_string(), None),
        };
        let q = p.word();
        Ok(match q {
            "sub" | "eq" | "strict" => {
                let a = self.ty(p)?;
                let b = self.ty(p)?;
                let mut state = c.new_type_checker_state(false, false);
                let v = match q {
                    "sub" => AbstractTypeChecker::is_subtype_of(&mut state, a, b),
                    "eq" => AbstractTypeChecker::equal_types(&mut state, a, b),
                    _ => ktrs_sema::typesystem::strict_equality::strict_equal_types(c, a, b),
                };
                (v.to_string(), None)
            }
            "cst" => r(ktrs_sema::typesystem::common_supertype::common_super_type(c, &self.types(p)?)),
            "intersect" => r(c.intersect_types(&self.types(p)?)),
            "capture" => opt(c.capture_from_expression(self.ty(p)?)),
            "capture_subtyping" => opt(c.capture_from_arguments(self.ty(p)?, CaptureStatus::ForSubtyping)),
            "super" | "subtype" => {
                let conf = Self::conf(p.word())?;
                let t = self.ty(p)?;
                let a = ConeTypeApproximator::new(c);
                opt(if q == "super" { a.approximate_to_super_type(t, conf) } else { a.approximate_to_sub_type(t, conf) })
            }
            "nullable" => (c.can_be_null(self.ty(p)?, true).to_string(), None),
            "dnn" => r(c.make_definitely_not_null_or_not_null(self.ty(p)?, false)),
            "infer" => {
                let rest = std::str::from_utf8(&p.s[p.pos..]).map_err(|e| e.to_string())?.to_string();
                p.pos = p.s.len();
                (self.infer(&rest)?, None)
            }
            "withnull" => {
                let t = self.ty(p)?;
                let n = p.word() == "true";
                r(c.with_nullability(t, n))
            }
            _ => return Err(format!("unknown query {q}")),
        })
    }
}

impl Script {
    /// `infer <P>... ; <constraint> ; ...`: fresh type-parameter-based variables for the
    /// listed parameters with their declared upper bounds (`CreateFreshTypeVariableSubstitutorStage`),
    /// then `sub A B` / `eq A B` (argument positions), `recv A B` (receiver), `expect R E`
    /// (expected type) with `#P` substituted by the variables, completed in FULL mode with the
    /// return type of `ret R`: `P=<fixed type>... | <errors> | contradiction=<bool>`.
    fn infer(&self, text: &str) -> Result<String, String> {
        use ktrs_resolve::inference::completer::{complete, AtomRef, CompletionHost};
        use ktrs_resolve::inference::completion::ConstraintSystemCompletionMode;
        use ktrs_resolve::inference::components::{new_type_parameter_based_type_variable, InferenceComponents};
        use ktrs_resolve::inference::dependency_provider::TypeVariableDependencyInformationProvider;
        use ktrs_resolve::inference::model::position::{ConstraintPosition, ConstraintSystemError as E, ElementRef};
        use ktrs_resolve::inference::model::system::NewConstraintSystemImpl;
        use ktrs_sema::typesystem::substitution::{ConeSubstitutor, ConeSubstitutorByMap};
        use ktrs_sema::types::TypeVarId;

        use ktrs_resolve::inference::postponed::{
            ConePostponedAtomKind, FunctionLikeAtomMarker, LambdaWithTypeVariableAsExpectedTypeMarker, PostponedAtomWithRevisableExpectedType,
            PostponedResolvedAtomMarker, RevisableAtomKind,
        };
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;

        /// `lambda E I O B`: a resolved lambda (expected type E, input I, output O) whose body
        /// has type B.
        struct Lambda {
            expected: TypeId,
            inputs: Vec<TypeId>,
            output: TypeId,
            body: TypeId,
            analyzed: Cell<bool>,
        }
        impl PostponedResolvedAtomMarker for Lambda {
            fn expected_type(&self) -> Option<TypeId> {
                Some(self.expected)
            }
            fn analyzed(&self) -> bool {
                self.analyzed.get()
            }
            fn cone_kind(&self) -> ConePostponedAtomKind {
                ConePostponedAtomKind::ResolvedLambda
            }
            fn as_function_like(&self) -> Option<&dyn FunctionLikeAtomMarker> {
                Some(self)
            }
        }
        impl FunctionLikeAtomMarker for Lambda {
            fn input_types(&self) -> Vec<TypeId> {
                self.inputs.clone()
            }
            fn output_type(&self) -> Option<TypeId> {
                Some(self.output)
            }
        }
        /// `tvlambda E N B`: a lambda with N parameters without declared types, a type variable
        /// E as expected type and body type B.
        struct TvLambda {
            expected: TypeId,
            parameters: usize,
            body: TypeId,
            revised: Cell<Option<TypeId>>,
            declared: RefCell<Option<Vec<Option<TypeId>>>>,
            registered: RefCell<Vec<TypeVarId>>,
            analyzed: Cell<bool>,
        }
        impl PostponedResolvedAtomMarker for TvLambda {
            fn expected_type(&self) -> Option<TypeId> {
                Some(self.expected)
            }
            fn analyzed(&self) -> bool {
                self.analyzed.get()
            }
            fn cone_kind(&self) -> ConePostponedAtomKind {
                ConePostponedAtomKind::LambdaWithTypeVariableAsExpectedType
            }
            fn as_function_like(&self) -> Option<&dyn FunctionLikeAtomMarker> {
                Some(self)
            }
            fn as_revisable(&self) -> Option<&dyn PostponedAtomWithRevisableExpectedType> {
                Some(self)
            }
        }
        impl FunctionLikeAtomMarker for TvLambda {
            fn input_types(&self) -> Vec<TypeId> {
                vec![self.expected]
            }
            fn output_type(&self) -> Option<TypeId> {
                None
            }
        }
        impl PostponedAtomWithRevisableExpectedType for TvLambda {
            fn revised_expected_type(&self) -> Option<TypeId> {
                self.revised.get()
            }
            fn revise_expected_type(&self, t: TypeId) {
                self.revised.set(Some(t));
            }
            fn registered_type_variables(&self) -> Vec<TypeVarId> {
                self.registered.borrow().clone()
            }
            fn add_registered_type_variables(&self, vs: &[TypeVarId]) {
                self.registered.borrow_mut().extend_from_slice(vs);
            }
            fn revisable_kind(&self) -> RevisableAtomKind<'_> {
                RevisableAtomKind::Lambda(self)
            }
            fn create_argument_constraint_position(&self) -> ConstraintPosition {
                ConstraintPosition::RegularArgument { argument: ElementRef(3) }
            }
            fn is_function_expression(&self) -> bool {
                false
            }
            fn is_function_expression_with_receiver(&self) -> bool {
                false
            }
            fn context_parameter_count_of_function_expression(&self) -> usize {
                0
            }
            fn is_lambda(&self) -> bool {
                true
            }
            fn is_suspend(&self) -> bool {
                false
            }
        }
        impl LambdaWithTypeVariableAsExpectedTypeMarker for TvLambda {
            fn parameter_types_from_declaration(&self) -> Option<Vec<Option<TypeId>>> {
                self.declared.borrow().clone()
            }
            fn update_parameter_types_from_declaration(&self, types: Option<Vec<Option<TypeId>>>) {
                *self.declared.borrow_mut() = types;
            }
            fn extract_lambda_parameter_types_from_declaration(&self) -> Option<Vec<Option<TypeId>>> {
                (self.parameters > 0).then(|| vec![None; self.parameters])
            }
        }
        enum Atom {
            Lambda(Rc<Lambda>),
            Tv(Rc<TvLambda>),
        }
        impl Atom {
            fn atom_ref(&self) -> AtomRef {
                match self {
                    Atom::Lambda(l) => l.clone(),
                    Atom::Tv(l) => l.clone(),
                }
            }
        }
        struct Host {
            vars: Vec<TypeVarId>,
            atoms: Vec<Atom>,
            log: Vec<String>,
        }
        impl Host {
            fn index_of(&self, atom: &AtomRef) -> usize {
                self.atoms.iter().position(|a| Rc::ptr_eq(&a.atom_ref(), atom)).expect("atom of the host")
            }
        }
        impl CompletionHost for Host {
            type StaticReceiverState = ();
            fn ordered_not_analyzed_postponed_arguments(&self) -> Vec<AtomRef> {
                self.atoms.iter().map(|a| a.atom_ref()).filter(|a| !a.analyzed()).collect()
            }
            fn ordered_type_variables(&self) -> Vec<TypeVarId> {
                let mut v = self.vars.clone();
                for a in &self.atoms {
                    if let Atom::Tv(l) = a {
                        v.extend(l.registered.borrow().iter().copied());
                    }
                }
                v
            }
            fn find_statement_of_first_atom_with_variable(&self, _: TypeVarId) -> Option<ElementRef> {
                Some(ElementRef(100))
            }
            fn first_top_level_atom_expression(&self) -> Option<ElementRef> {
                Some(ElementRef(100))
            }
            fn analyze(&mut self, c: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef, with_pcla_session: bool) {
                let i = self.index_of(atom);
                match &self.atoms[i] {
                    Atom::Lambda(l) => {
                        let s = c.build_current_substitutor();
                        let inputs: Vec<String> = l.inputs.iter().map(|t| format!("{:?}", s.substitute_or_self(c.ctx(), *t))).collect();
                        self.log.push(format!("analyze{}({})", if with_pcla_session { "PCLA" } else { "" }, inputs.join(", ")));
                        // The return type with the fixed variables substituted, as body
                        // resolution sees it.
                        let output = s.substitute_or_self(c.ctx(), l.output);
                        c.add_subtype_constraint(
                            l.body,
                            output,
                            ConstraintPosition::LambdaArgument { anonymous_function: ElementRef(1), return_expression: Some(ElementRef(2)), with_coercion_to_unit: false },
                        );
                        l.analyzed.set(true);
                    }
                    Atom::Tv(l) => {
                        self.log.push("analyzeTv".to_string());
                        l.analyzed.set(true);
                    }
                }
            }
            fn analyze_context_sensitive_alternative(&mut self, _: &mut NewConstraintSystemImpl<'_>, _: &AtomRef) {
                unreachable!()
            }
            fn analyze_static_receiver_state(&mut self, _: &mut NewConstraintSystemImpl<'_>, _: ()) {
                unreachable!()
            }
            fn find_first_atom_with_expected_type_as_static_receiver_for_fixation(
                &self,
                _: &NewConstraintSystemImpl<'_>,
                _: &[AtomRef],
                _: &TypeVariableDependencyInformationProvider,
            ) -> Option<((), bool)> {
                None
            }
            fn transform_to_resolved_lambda(&mut self, _: &mut NewConstraintSystemImpl<'_>, atom: &AtomRef, revised: TypeId) {
                let i = self.index_of(atom);
                let Atom::Tv(l) = &self.atoms[i] else { unreachable!() };
                self.log.push(format!("transform({revised:?})"));
                let args: Vec<TypeId> = revised.type_arguments().iter().filter_map(|a| a.type_or_none()).collect();
                let (output, inputs) = args.split_last().expect("function type arguments");
                let resolved = Lambda { expected: revised, inputs: inputs.to_vec(), output: *output, body: l.body, analyzed: Cell::new(false) };
                self.atoms[i] = Atom::Lambda(Rc::new(resolved));
            }
        }

        let parts: Vec<&str> = text.split(';').collect();
        let mut params = Vec::new();
        for n in parts[0].split_whitespace() {
            params.push(*self.params.get(n).ok_or(format!("unknown param {n}"))?);
        }
        let ctx = TypeContext::new(self.env);
        let approximator: &'static ConeTypeApproximator<'static> = Box::leak(Box::new(ConeTypeApproximator::new(ctx)));
        let components: &'static InferenceComponents<'static> = Box::leak(Box::new(InferenceComponents::new(ctx, approximator)));
        let mut c = components.create_constraint_system();
        let vars: Vec<TypeVarId> = params.iter().map(|p| new_type_parameter_based_type_variable(*p)).collect();
        let substitution = ConeSubstitutorByMap::create(params.iter().zip(&vars).map(|(p, v)| (*p, ctx.type_variable_default_type(*v))).collect(), false);
        let subst = |t: TypeId| match &substitution {
            Some(s) => s.substitute_or_self(ctx, t),
            None => t,
        };
        for v in &vars {
            c.register_variable(*v);
        }
        for (p, v) in params.iter().zip(&vars) {
            for bound in ctx.get_upper_bounds(*p) {
                c.add_subtype_constraint(ctx.type_variable_default_type(*v), subst(*bound), ConstraintPosition::DeclaredUpperBound);
            }
        }
        let mut ret = None;
        let mut n = 0;
        let mut atoms = Vec::new();
        for part in &parts[1..] {
            let mut q = Parser { s: part.as_bytes(), pos: 0 };
            let op = q.word();
            let a = subst(self.ty(&mut q)?);
            match op {
                "ret" => ret = Some(a),
                "lambda" => {
                    let input = subst(self.ty(&mut q)?);
                    let output = subst(self.ty(&mut q)?);
                    let body = subst(self.ty(&mut q)?);
                    atoms.push(Atom::Lambda(Rc::new(Lambda { expected: a, inputs: vec![input], output, body, analyzed: Cell::new(false) })));
                }
                "tvlambda" => {
                    let parameters: usize = q.word().parse().map_err(|e| format!("{e}"))?;
                    let body = subst(self.ty(&mut q)?);
                    atoms.push(Atom::Tv(Rc::new(TvLambda {
                        expected: a,
                        parameters,
                        body,
                        revised: Cell::new(None),
                        declared: RefCell::new(None),
                        registered: RefCell::new(Vec::new()),
                        analyzed: Cell::new(false),
                    })));
                }
                "sub" | "eq" | "recv" | "expect" => {
                    let b = subst(self.ty(&mut q)?);
                    let position = match op {
                        "recv" => ConstraintPosition::Receiver { receiver: ElementRef(n) },
                        "expect" => ConstraintPosition::ExpectedType,
                        _ => ConstraintPosition::RegularArgument { argument: ElementRef(n) },
                    };
                    n += 1;
                    if op == "eq" {
                        c.add_equality_constraint(a, b, position);
                    } else {
                        c.add_subtype_constraint(a, b, position);
                    }
                }
                _ => return Err(format!("unknown inference operation {op}")),
            }
        }
        let ret = ret.ok_or("no ret")?;
        c.as_constraint_system_completer_context();
        let mut host = Host { vars: vars.clone(), atoms, log: Vec::new() };
        complete(&mut c, ConstraintSystemCompletionMode::Full, ret, &mut host, false);
        let name = |v: TypeVarId| v.data().debug_name.as_str().to_string();
        let fixed: Vec<String> = vars
            .iter()
            .map(|v| match c.fixed_type_variables().get(v) {
                Some(t) => format!("{}={:?}", name(*v), t),
                None => format!("{}=-", name(*v)),
            })
            .collect();
        let errors: Vec<String> = c
            .errors()
            .iter()
            .map(|e| match &**e {
                E::NewConstraintError { lower_type, upper_type, .. } => format!("NewConstraintError({lower_type:?}, {upper_type:?})"),
                E::NewConstraintWarning { lower_type, upper_type, .. } => format!("NewConstraintWarning({lower_type:?}, {upper_type:?})"),
                E::CapturedTypeFromSubtyping { type_variable, constraint_type, .. } => format!("CapturedTypeFromSubtyping({}, {constraint_type:?})", name(*type_variable)),
                E::NotEnoughInformationForTypeParameter { type_variable, .. } => format!("NotEnoughInformation({})", name(*type_variable)),
                E::InferredIntoDeclaredUpperBounds { type_variable } => format!("InferredIntoDeclaredUpperBounds({})", name(*type_variable)),
                E::ConstrainingTypeIsError { type_variable, constraint_type, .. } => format!("ConstrainingTypeIsError({}, {constraint_type:?})", name(*type_variable)),
                E::InferredEmptyIntersection { is_error, incompatible_types, type_variable, .. } => {
                    let ts: Vec<String> = incompatible_types.iter().map(|t| format!("{t:?}")).collect();
                    format!("InferredEmptyIntersection({}, {is_error}, [{}])", name(*type_variable), ts.join(", "))
                }
                E::OnlyInputTypesDiagnostic { type_variable } => format!("OnlyInputTypes({})", name(*type_variable)),
                E::MultiLambdaBuilderInferenceRestriction { .. } => "MultiLambdaBuilderInferenceRestriction".to_string(),
            })
            .collect();
        let mut out = format!("{} | {} | contradiction={}", fixed.join(" "), errors.join(", "), c.has_contradiction());
        if !host.log.is_empty() {
            out.push_str(&format!(" | {}", host.log.join(", ")));
        }
        Ok(out)
    }
}

fn kind(s: &str) -> Result<ClassKind, String> {
    Ok(match s {
        "class" => ClassKind::Class,
        "interface" => ClassKind::Interface,
        "enum" => ClassKind::EnumClass,
        "object" => ClassKind::Object,
        "annotation" => ClassKind::AnnotationClass,
        _ => return Err(format!("unknown class kind {s}")),
    })
}

fn modality(s: &str) -> Result<Modality, String> {
    Ok(match s {
        "final" => Modality::Final,
        "open" => Modality::Open,
        "abstract" => Modality::Abstract,
        "sealed" => Modality::Sealed,
        _ => return Err(format!("unknown modality {s}")),
    })
}

/// Runs a script; one output line per `q` (a panic prints `panic`, a query that cannot be
/// evaluated `error`).
pub fn run(text: &str) -> Result<String, String> {
    std::panic::set_hook(Box::new(|_| {}));
    // Declarations first: the environment is complete before any query runs.
    let mut env = Env::default();
    let mut params: HashMap<String, TypeParamId> = HashMap::new();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty() && !l.starts_with("//")).collect();
    for l in &lines {
        let mut p = Parser { s: l.as_bytes(), pos: 0 };
        if p.word() == "param" {
            let name = p.word().to_string();
            let v = match p.word() {
                "in" => Variance::In,
                "out" => Variance::Out,
                _ => Variance::Invariant,
            };
            let id = TypeParamId::alloc(TypeParamData {
                name: Name::new(&name),
                variance: v,
                is_reified: false,
                owner: OnceLock::new(),
                bounds: OnceLock::new(),
                annotations: OnceLock::new(),
            });
            params.insert(name, id);
        }
    }
    let script0 = Script { env: Box::leak(Box::new(Env::default())), params: params.clone(), vars: HashMap::new() };
    for l in &lines {
        let mut p = Parser { s: l.as_bytes(), pos: 0 };
        match p.word() {
            "class" => {
                let id = ClassId::from_string(p.word());
                let k = kind(p.word())?;
                let m = modality(p.word())?;
                let mut ps = Vec::new();
                while !p.eat(b':') {
                    let n = p.word();
                    ps.push(*params.get(n).ok_or(format!("unknown param {n}"))?);
                }
                let supertypes = script0.types(&mut p)?;
                env.classes.insert(
                    id,
                    Entry {
                        info: ClassInfo { like: ClassLikeKind::Class(k), status: Status { visibility: Visibility::Public, modality: m, flags: 0 } },
                        params: Box::leak(ps.into_boxed_slice()),
                        supertypes: Box::leak(supertypes.into_boxed_slice()),
                    },
                );
            }
            "bounds" => {
                let n = p.word();
                let id = *params.get(n).ok_or(format!("unknown param {n}"))?;
                p.eat(b':');
                let b = script0.types(&mut p)?;
                id.data().bounds.set(b.into()).map_err(|_| format!("bounds of {n} set twice"))?;
            }
            "language" => {
                let v = p.word();
                let (major, minor) = v.split_once('.').ok_or(format!("bad language version {v}"))?;
                env.language = Some(ktrs_sema::typesystem::LanguageVersion {
                    major: major.parse().map_err(|e| format!("{e}"))?,
                    minor: minor.parse().map_err(|e| format!("{e}"))?,
                });
            }
            "alias" => {
                let id = ClassId::from_string(p.word());
                p.eat(b'=');
                env.aliases.insert(id, script0.ty(&mut p)?);
            }
            _ => {}
        }
    }
    let mut script = Script { env: Box::leak(Box::new(env)), params, vars: HashMap::new() };
    let mut out = String::new();
    for l in &lines {
        let mut p = Parser { s: l.as_bytes(), pos: 0 };
        match p.word() {
            "q" => {
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| script.query(&mut p)));
                match r {
                    Ok(Ok((text, _))) => out.push_str(&text),
                    // e.g. a `$v` whose `let` produced no type
                    Ok(Err(_)) => out.push_str("error"),
                    Err(_) => out.push_str("panic"),
                }
                out.push('\n');
            }
            "let" => {
                let name = p.word().to_string();
                p.eat(b'=');
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| script.query(&mut p)));
                match r {
                    Ok(Ok((_, Some(t)))) => {
                        script.vars.insert(name, t);
                    }
                    Ok(Ok((_, None))) | Ok(Err(_)) | Err(_) => {}
                }
            }
            _ => {}
        }
    }
    Ok(out)
}
