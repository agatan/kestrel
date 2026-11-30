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
    fn supports_feature(&self, _feature: LanguageFeature) -> bool {
        true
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
            "withnull" => {
                let t = self.ty(p)?;
                let n = p.word() == "true";
                r(c.with_nullability(t, n))
            }
            _ => return Err(format!("unknown query {q}")),
        })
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
