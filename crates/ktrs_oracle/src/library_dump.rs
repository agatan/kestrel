//! Library symbol dumps for the Go rewrite's differential tests: the deserialized classes and
//! top-level callables of a classpath (`ktrs_resolve::library`), rendered with `render_class` /
//! `render_callable` plus the side-table data those leave out (`go/internal/resolve/library`
//! prints the same form).
//!
//! The query list has one request per line: `class <id>`, `package <fq name>` (the sorted
//! callable names of the package, then the callables of each name) or
//! `callables <fq name> <name>`.

use std::sync::Arc;

use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_resolve::dfa::contracts::{BooleanExpression, EffectDeclaration, LogicOperationKind, ResolvedContract};
use ktrs_resolve::library::extras::{self, ContainerSource, ValueClassRepresentation};
use ktrs_resolve::library::render::{render_annotation, render_callable, render_class, render_const, render_modifiers, render_type};
use ktrs_resolve::library::{BuiltinsProvider, JvmLibraryProvider, LibraryOptions, OptionalAnnotationClassesProvider};
use ktrs_resolve::providers::{Callables, SymbolProvider};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{AnnotationValue, CallableSymbol, ClassSymbol};
use ktrs_sema::types::{TypeId, TypeParamId};

pub struct Providers {
    library: Arc<JvmLibraryProvider>,
    builtins: BuiltinsProvider,
    optional: OptionalAnnotationClassesProvider,
}

pub fn providers(roots: &[String]) -> Providers {
    let classpath = Arc::new(Classpath::new(roots.iter().map(std::path::PathBuf::from), ClasspathOptions::default()));
    let options = LibraryOptions::default();
    let library = Arc::new(JvmLibraryProvider::new(classpath.clone(), options, None));
    Providers {
        builtins: BuiltinsProvider::new(classpath, None, options),
        optional: OptionalAnnotationClassesProvider::new(library.clone()),
        library,
    }
}

impl Providers {
    fn class_like(&self, id: ClassId) -> Option<ClassSymbol> {
        self.library.class_like(id).or_else(|| self.builtins.class_like(id)).or_else(|| self.optional.class_like(id))
    }

    fn callables(&self, package: FqName, name: Name) -> Callables {
        let mut out = Callables::new();
        self.library.top_level_callables(package, name, &mut out);
        self.builtins.top_level_callables(package, name, &mut out);
        self.optional.top_level_callables(package, name, &mut out);
        out
    }
}

pub fn dump(p: &Providers, queries: &[String]) -> String {
    let mut out = String::new();
    for q in queries {
        let parts: Vec<&str> = q.split(' ').collect();
        match parts.as_slice() {
            ["class", id] => {
                out.push_str(&format!("== class {id}\n"));
                match p.class_like(ClassId::from_string(id)) {
                    Some(c) => {
                        out.push_str(&render_class(c));
                        out.push_str(&class_extras(c));
                    }
                    None => out.push_str("absent\n"),
                }
            }
            ["package", fq] => {
                let package = FqName::parse(fq);
                let mut names: Vec<String> = p.library.top_level_callable_names(package).iter().map(|n| n.as_str().to_string()).collect();
                names.sort();
                out.push_str(&format!("== package {fq}\n"));
                for n in &names {
                    out.push_str(n);
                    out.push('\n');
                }
                for n in &names {
                    callables_into(p, package, fq, n, &mut out);
                }
            }
            ["callables", fq, name] => callables_into(p, FqName::parse(fq), fq, name, &mut out),
            _ => out.push_str(&format!("== bad query {q}\n")),
        }
    }
    out
}

/// Loads every queried class and callable; the number of symbols found.
pub fn load_all(roots: &[String], queries: &[String]) -> usize {
    let p = providers(roots);
    queries.iter().map(|q| load_one(&p, q)).sum()
}

/// `load_all` with the queries spread over `threads` threads sharing the providers.
pub fn load_all_par(roots: &[String], queries: &[String], threads: usize) -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    let p = providers(roots);
    let (next, found) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Relaxed);
                if i >= queries.len() {
                    break;
                }
                found.fetch_add(load_one(&p, &queries[i]), Relaxed);
            });
        }
    });
    found.into_inner()
}

fn load_one(p: &Providers, q: &str) -> usize {
    let parts: Vec<&str> = q.split(' ').collect();
    match parts.as_slice() {
        ["class", id] => usize::from(p.class_like(ClassId::from_string(id)).is_some()),
        ["package", fq] => {
            let package = FqName::parse(fq);
            p.library.top_level_callable_names(package).into_iter().map(|n| p.callables(package, n).len()).sum()
        }
        ["callables", fq, name] => p.callables(FqName::parse(fq), Name::new(name)).len(),
        _ => 0,
    }
}

fn callables_into(p: &Providers, package: FqName, fq: &str, name: &str, out: &mut String) {
    out.push_str(&format!("== callables {fq} {name}\n"));
    for c in p.callables(package, Name::new(name)) {
        out.push_str(&render_callable(c));
        callable_extras_into(c, 0, out);
    }
}

fn pad(indent: usize, out: &mut String) {
    for _ in 0..indent {
        out.push_str("    ");
    }
}

fn type_ref(t: TypeId) -> String {
    format!("R|{}|", render_type(t))
}

fn annotation_list(list: &[AnnotationValue]) -> String {
    let shown: Vec<String> = list.iter().map(render_annotation).collect();
    format!("[{}]", shown.join(", "))
}

fn container(c: &Option<Arc<ContainerSource>>) -> String {
    match c {
        None => "-".to_string(),
        Some(c) => format!(
            "{}|{}|{}|{}|{}|{}",
            c.internal_name,
            c.facade_internal_name.as_deref().unwrap_or(""),
            c.metadata_version,
            c.is_incompatible,
            c.is_pre_release,
            c.is_unstable_jvm_ir_binary
        ),
    }
}

fn contract(c: &ResolvedContract) -> String {
    let shown: Vec<String> = c.effects.iter().map(effect).collect();
    format!("[{}]", shown.join(", "))
}

fn effect(e: &EffectDeclaration) -> String {
    match e {
        EffectDeclaration::Returns(c) => format!("returns({c:?})"),
        EffectDeclaration::CallsInPlace { parameter_index, kind } => format!("callsInPlace({parameter_index}, {kind:?})"),
        EffectDeclaration::Conditional { effect: e, condition } => format!("{} -> {}", effect(e), boolean(condition)),
        EffectDeclaration::ConditionalReturns { arguments_condition, returns_effect } => {
            format!("{} => {}", boolean(arguments_condition), effect(returns_effect))
        }
        EffectDeclaration::HoldsIn { arguments_condition, parameter_index } => {
            format!("holdsIn({}, {parameter_index})", boolean(arguments_condition))
        }
        EffectDeclaration::Other => "other".to_string(),
    }
}

fn boolean(e: &BooleanExpression) -> String {
    let neg = |n: bool| if n { "!" } else { "" };
    match e {
        BooleanExpression::Constant(b) => b.to_string(),
        BooleanExpression::Not(e) => format!("!({})", boolean(e)),
        BooleanExpression::IsInstance { parameter_index, ty, is_negated } => {
            format!("{}is({parameter_index}, {})", neg(*is_negated), ktrs_sema::render::render_type(*ty))
        }
        BooleanExpression::IsNull { parameter_index, is_negated } => format!("{}isNull({parameter_index})", neg(*is_negated)),
        BooleanExpression::BooleanParameter { parameter_index } => format!("p{parameter_index}"),
        BooleanExpression::Binary { left, right, kind } => {
            let op = match kind {
                LogicOperationKind::And => " && ",
                LogicOperationKind::Or => " || ",
            };
            format!("({}{op}{})", boolean(left), boolean(right))
        }
        BooleanExpression::Other => "other".to_string(),
    }
}

fn type_param_extras(params: &[TypeParamId], indent: usize, out: &mut String) {
    for p in params {
        let a = extras::type_parameter_annotations(*p);
        if a.is_empty() {
            continue;
        }
        pad(indent, out);
        out.push_str(&format!("type parameter {}: {}\n", p.name(), annotation_list(a)));
    }
}

fn sorted_names<V>(m: &rustc_hash::FxHashMap<Name, V>) -> Vec<Name> {
    let mut names: Vec<Name> = m.keys().copied().collect();
    names.sort_by_key(|n| n.as_str().to_string());
    names
}

fn class_extras(c: ClassSymbol) -> String {
    let mut out = format!("extras {}:", c.class_id().as_string());
    if let Some(e) = extras::class_extras(c) {
        out.push_str(&format!(" container={}", container(&e.container)));
        if let Some(m) = &e.module_name {
            out.push_str(&format!(" module={m}"));
        }
        match &e.value_class {
            Some(ValueClassRepresentation::Inline { underlying_property_name, underlying_type }) => {
                out.push_str(&format!(" value=inline({underlying_property_name}: {})", type_ref(*underlying_type)))
            }
            Some(ValueClassRepresentation::Full { fields: None }) => out.push_str(" value=full(none)"),
            Some(ValueClassRepresentation::Full { fields: Some(f) }) => {
                let shown: Vec<String> = f.iter().map(|(n, t)| format!("{n}: {}", type_ref(*t))).collect();
                out.push_str(&format!(" value=full([{}])", shown.join(", ")))
            }
            None => {}
        }
        if !e.context_receivers.is_empty() {
            let shown: Vec<String> = e.context_receivers.iter().map(|t| type_ref(*t)).collect();
            out.push_str(&format!(" contextReceivers=[{}]", shown.join(", ")));
        }
        if e.is_new_place_for_body_generation {
            out.push_str(" newPlaceForBodyGeneration");
        }
    }
    out.push('\n');
    let d = c.data();
    type_param_extras(&d.type_parameters, 1, &mut out);
    if let Some(m) = d.members.get() {
        for c in &m.constructors {
            callable_extras_into(*c, 1, &mut out);
        }
        for n in sorted_names(&m.callables) {
            for c in &m.callables[&n] {
                callable_extras_into(*c, 1, &mut out);
            }
        }
    }
    out
}

fn callable_extras_into(s: CallableSymbol, indent: usize, out: &mut String) {
    let d = s.data();
    pad(indent, out);
    out.push_str(&format!("{}:", d.id.name));
    if let Some(e) = extras::callable_extras(s) {
        out.push_str(&format!(" rv={:?}", e.return_value_status));
        if e.container.is_some() {
            out.push_str(&format!(" container={}", container(&e.container)));
        }
        if !e.receiver_annotations.is_empty() {
            out.push_str(&format!(" receiver={}", annotation_list(&e.receiver_annotations)));
        }
        if let Some(b) = e.has_backing_field {
            out.push_str(&format!(" hasBackingField={b}"));
        }
        if e.is_from_annotation_class {
            out.push_str(" fromAnnotationClass");
        }
        if e.is_primary_constructor {
            out.push_str(" primary");
        }
    }
    if let Some(c) = extras::contract(s) {
        out.push_str(&format!(" contract={}", contract(c)));
    }
    out.push('\n');
    type_param_extras(&d.type_parameters, indent + 1, out);
    if let Some(sig) = d.signature.get() {
        for p in sig.context_parameters.iter().chain(sig.value_parameters.iter()) {
            let Some(ps) = p.symbol else { continue };
            let pd = ps.data();
            let annotations = pd.annotations.get().map_or(&[][..], |a| &a[..]);
            let default = pd.constant.get().cloned().flatten();
            if annotations.is_empty() && default.is_none() {
                continue;
            }
            pad(indent + 1, out);
            out.push_str(&format!("parameter {}: {}", p.name, annotation_list(annotations)));
            if let Some(v) = default {
                out.push_str(&format!(" default={}", render_const(&v)));
            }
            out.push('\n');
        }
    }
    if let Some(a) = d.accessors.get() {
        for (what, acc) in [("getter", a.getter), ("setter", a.setter), ("field", a.backing_field)] {
            let Some(acc) = acc else { continue };
            let ad = acc.data();
            let annotations = ad.annotations.get().map_or(&[][..], |a| &a[..]);
            pad(indent + 1, out);
            out.push_str(&format!(
                "{what}: {} {}",
                ad.status.get().map(|s| render_modifiers(*s)).unwrap_or_default(),
                annotation_list(annotations)
            ));
            if let Some(c) = extras::contract(acc) {
                out.push_str(&format!(" contract={}", contract(c)));
            }
            out.push('\n');
            if what == "setter" {
                if let Some(sig) = ad.signature.get() {
                    for p in &sig.value_parameters {
                        let Some(ps) = p.symbol else { continue };
                        let pa = ps.data().annotations.get().map_or(&[][..], |a| &a[..]);
                        if !pa.is_empty() {
                            pad(indent + 2, out);
                            out.push_str(&format!("parameter {}: {}\n", p.name, annotation_list(pa)));
                        }
                    }
                }
            }
        }
    }
}
