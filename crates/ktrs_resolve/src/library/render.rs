//! Debug rendering of symbols in the style of `FirRenderer` output for deserialized
//! declarations (`public abstract interface List<out E> : R|kotlin/collections/Collection<E>|`),
//! for eyeballing and diffing against kotlinc dumps.

use std::fmt::Write;

use ktrs_sema::hir::{ClassKind, Modality, Visibility};
use ktrs_sema::symbols::{
    status_flags as sf, AnnotationValue, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol,
    ConstValue, Status,
};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId, Variance};

/// Renders a class-like symbol with its members (nested classes are listed by name).
pub fn render_class(symbol: ClassSymbol) -> String {
    let mut out = String::new();
    render_class_into(symbol, 0, &mut out);
    out
}

pub fn render_callable(symbol: CallableSymbol) -> String {
    let mut out = String::new();
    render_callable_into(symbol, 0, &mut out);
    out
}

/// The modifiers of a status (`public final inline`), for the Go rewrite's differential dumps.
pub fn render_modifiers(s: Status) -> String {
    modifiers(s)
}

/// An annotation as rendered on declarations (`@R|kotlin.Deprecated|(message = String(x))`).
pub fn render_annotation(a: &AnnotationValue) -> String {
    let mut out = String::new();
    annotation_into(a, &mut out);
    out
}

/// A constant value as rendered in defaults and annotation arguments.
pub fn render_const(v: &ConstValue) -> String {
    let mut out = String::new();
    const_into(v, &mut out);
    out
}

/// `ConeType` rendering as `FirRenderer` prints resolved type refs (without the `R|..|`).
pub fn render_type(t: TypeId) -> String {
    let mut s = String::new();
    type_into(t, &mut s);
    s
}

fn type_into(t: TypeId, out: &mut String) {
    let attrs = t.attrs();
    for a in &attrs.annotations {
        let _ = write!(out, "@R|{}|() ", a.as_fq_name());
    }
    if attrs.flags & ktrs_sema::types::attr_flags::EXTENSION_FUNCTION_TYPE != 0 {
        out.push_str("@ExtensionFunctionType ");
    }
    match t.kind() {
        TypeKind::Class {
            class,
            args,
            nullable,
        } => {
            out.push_str(&class.as_string());
            if !args.is_empty() {
                out.push('<');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    projection_into(*a, out);
                }
                out.push('>');
            }
            if *nullable {
                out.push('?');
            }
        }
        TypeKind::TypeParameter { param, nullable } => {
            out.push_str(param.name().as_str());
            if *nullable {
                out.push('?');
            }
        }
        TypeKind::Flexible { lower, upper } => {
            if lower.attrs().flags & ktrs_sema::types::attr_flags::RAW != 0 {
                out.push_str("raw ");
            }
            out.push_str("ft<");
            type_into(*lower, out);
            out.push_str(", ");
            type_into(*upper, out);
            out.push('>');
        }
        TypeKind::DefinitelyNotNull { original } => {
            type_into(*original, out);
            out.push_str(" & Any");
        }
        _ => out.push_str(&ktrs_sema::render::render_type(t)),
    }
    if let Some(abbreviation) = attrs.abbreviation {
        out.push_str(" /* = ");
        type_into(abbreviation, out);
        out.push_str(" */");
    }
}

fn projection_into(p: Projection, out: &mut String) {
    match p {
        Projection::Star => out.push('*'),
        Projection::Invariant(t) | Projection::Conflicting(t) => type_into(t, out),
        Projection::In(t) => {
            out.push_str("in ");
            type_into(t, out);
        }
        Projection::Out(t) => {
            out.push_str("out ");
            type_into(t, out);
        }
    }
}

fn type_ref(t: TypeId) -> String {
    format!("R|{}|", render_type(t))
}

fn visibility(v: Visibility) -> &'static str {
    match v {
        Visibility::Public => "public",
        Visibility::Protected => "protected",
        Visibility::Internal => "internal",
        Visibility::Private => "private",
        Visibility::PrivateToThis => "private/*private to this*/",
        Visibility::Local => "local",
        Visibility::PackagePrivate => "public/*package*/",
        Visibility::ProtectedAndPackage => "protected/*protected and package*/",
        Visibility::Unknown => "unknown",
    }
}

fn modality(m: Modality) -> &'static str {
    match m {
        Modality::Final => "final",
        Modality::Sealed => "sealed",
        Modality::Open => "open",
        Modality::Abstract => "abstract",
    }
}

fn modifiers(s: Status) -> String {
    let mut out = format!("{} {}", visibility(s.visibility), modality(s.modality));
    for (f, word) in [
        (sf::EXPECT, "expect"),
        (sf::OVERRIDE, "override"),
        (sf::OPERATOR, "operator"),
        (sf::INFIX, "infix"),
        (sf::INLINE, "inline"),
        (sf::TAILREC, "tailrec"),
        (sf::EXTERNAL, "external"),
        (sf::CONST, "const"),
        (sf::LATEINIT, "lateinit"),
        (sf::INNER, "inner"),
        (sf::COMPANION, "companion"),
        (sf::DATA, "data"),
        (sf::SUSPEND, "suspend"),
        (sf::STATIC, "static"),
        (sf::FUN_INTERFACE, "fun"),
        (sf::VALUE_CLASS, "value"),
    ] {
        if s.has(f) {
            out.push(' ');
            out.push_str(word);
        }
    }
    out
}

fn const_into(v: &ConstValue, out: &mut String) {
    match v {
        ConstValue::String(s) => {
            let _ = write!(out, "String({s})");
        }
        ConstValue::Enum(c, n) => {
            let _ = write!(out, "Q|{}|.{}", c.as_string(), n);
        }
        ConstValue::Class(t) => {
            let _ = write!(out, "<getClass>(Q|{}|)", render_type(*t));
        }
        ConstValue::Annotation(a) => annotation_into(a, out),
        ConstValue::Array(items) => {
            out.push_str("<implicitArrayOf>(");
            for (i, e) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                const_into(e, out);
            }
            out.push(')');
        }
        other => {
            let _ = write!(out, "{other:?}");
        }
    }
}

fn annotation_into(a: &AnnotationValue, out: &mut String) {
    let _ = write!(out, "@R|{}|(", a.class_id.as_fq_name());
    for (i, (n, v)) in a.arguments.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{n} = ");
        const_into(v, out);
    }
    out.push(')');
}

fn annotations_into(list: Option<&[AnnotationValue]>, indent: usize, out: &mut String) {
    for a in list.into_iter().flatten() {
        pad(indent, out);
        annotation_into(a, out);
        out.push('\n');
    }
}

fn pad(indent: usize, out: &mut String) {
    for _ in 0..indent {
        out.push_str("    ");
    }
}

fn type_parameters(params: &[TypeParamId]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let rendered: Vec<String> = params
        .iter()
        .map(|p| {
            let d = p.data();
            let mut s = String::new();
            if d.is_reified {
                s.push_str("reified ");
            }
            match d.variance {
                Variance::In => s.push_str("in "),
                Variance::Out => s.push_str("out "),
                Variance::Invariant => {}
            }
            s.push_str(d.name.as_str());
            if let Some(bounds) = d.bounds.get() {
                let shown: Vec<String> = bounds.iter().map(|b| type_ref(*b)).collect();
                if shown.len() != 1 || shown[0] != "R|kotlin/Any?|" {
                    let _ = write!(s, " : {}", shown.join(", "));
                }
            }
            s
        })
        .collect();
    format!("<{}> ", rendered.join(", "))
}

fn render_class_into(symbol: ClassSymbol, indent: usize, out: &mut String) {
    let d = symbol.data();
    annotations_into(d.annotations.get().map(|a| &a[..]), indent, out);
    pad(indent, out);
    if let Some(s) = d.status.get() {
        out.push_str(&modifiers(*s));
        out.push(' ');
    }
    let keyword = match d.like {
        ClassLikeKind::TypeAlias => "typealias",
        ClassLikeKind::AnonymousObject => "object",
        ClassLikeKind::Class(k) => match k {
            ClassKind::Class => "class",
            ClassKind::Interface => "interface",
            ClassKind::EnumClass => "enum class",
            ClassKind::EnumEntry => "enum entry",
            ClassKind::AnnotationClass => "annotation class",
            ClassKind::Object => "object",
        },
    };
    let _ = write!(out, "{keyword} {}{}", symbol.class_id().as_string(), {
        let tp = type_parameters(&d.type_parameters);
        if tp.is_empty() {
            String::new()
        } else {
            tp.trim_end().to_string()
        }
    });
    if let Some(e) = d.alias_expansion.get() {
        let _ = writeln!(out, " = {}", type_ref(*e));
        return;
    }
    if let Some(s) = d.supertypes.get() {
        if !s.is_empty() {
            let shown: Vec<String> = s.iter().map(|t| type_ref(*t)).collect();
            let _ = write!(out, " : {}", shown.join(", "));
        }
    }
    out.push_str(" {\n");
    if let Some(m) = d.members.get() {
        for c in &m.constructors {
            render_callable_into(*c, indent + 1, out);
        }
        let mut names: Vec<_> = m.callables.keys().copied().collect();
        names.sort_by_key(|n| n.as_str());
        for n in names {
            for c in &m.callables[&n] {
                render_callable_into(*c, indent + 1, out);
            }
        }
        let mut nested: Vec<_> = m.classifiers.iter().collect();
        nested.sort_by_key(|(n, _)| n.as_str());
        for (_, id) in nested {
            pad(indent + 1, out);
            let _ = writeln!(out, "nested {}", id.as_string());
        }
    }
    if let Some(c) = d.companion {
        pad(indent + 1, out);
        let _ = writeln!(out, "companion object {c}");
    }
    if let Some(s) = d.sealed_inheritors.get() {
        pad(indent + 1, out);
        let shown: Vec<String> = s.iter().map(|c| c.as_string()).collect();
        let _ = writeln!(out, "sealed inheritors: [{}]", shown.join(", "));
    }
    pad(indent, out);
    out.push_str("}\n");
}

fn render_callable_into(symbol: CallableSymbol, indent: usize, out: &mut String) {
    let d = symbol.data();
    annotations_into(d.annotations.get().map(|a| &a[..]), indent, out);
    pad(indent, out);
    if let Some(s) = d.status.get() {
        out.push_str(&modifiers(*s));
        out.push(' ');
    }
    let sig = d.signature.get();
    let keyword = match d.kind {
        CallableKind::Function => "fun",
        CallableKind::Constructor => "constructor",
        CallableKind::Property => {
            if d.status.get().is_some_and(|s| s.has(sf::IS_VAR)) {
                "var"
            } else {
                "val"
            }
        }
        CallableKind::EnumEntry => "enum entry",
        CallableKind::Field => "field",
        _ => "callable",
    };
    out.push_str(keyword);
    out.push(' ');
    out.push_str(&type_parameters(&d.type_parameters));
    if let Some(s) = sig {
        if !s.context_parameters.is_empty() {
            let shown: Vec<String> = s
                .context_parameters
                .iter()
                .map(|p| format!("{}: {}", p.name, type_ref(p.ty)))
                .collect();
            let _ = write!(out, "context({}) ", shown.join(", "));
        }
        if let Some(r) = s.receiver {
            let _ = write!(out, "{}.", type_ref(r));
        }
    }
    out.push_str(if d.kind == CallableKind::Constructor {
        "<init>"
    } else {
        d.id.name.as_str()
    });
    if d.kind != CallableKind::Property && d.kind != CallableKind::EnumEntry {
        out.push('(');
        if let Some(s) = sig {
            for (i, p) in s.value_parameters.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if p.is_crossinline {
                    out.push_str("crossinline ");
                }
                if p.is_noinline {
                    out.push_str("noinline ");
                }
                if p.vararg_element.is_some() {
                    out.push_str("vararg ");
                }
                let _ = write!(out, "{}: {}", p.name, type_ref(p.ty));
                if p.has_default {
                    out.push_str(" = ");
                    match p
                        .symbol
                        .and_then(|s| s.data().constant.get().cloned().flatten())
                    {
                        Some(v) => const_into(&v, out),
                        None => out.push_str("..."),
                    }
                }
            }
        }
        out.push(')');
    }
    if let Some(t) = d.return_type.get() {
        let _ = write!(out, ": {}", type_ref(*t));
    }
    if let Some(Some(c)) = d.constant.get() {
        if d.kind == CallableKind::Property {
            out.push_str(" = ");
            const_into(c, out);
        }
    }
    out.push('\n');
    if let Some(a) = d.accessors.get() {
        for acc in [a.getter, a.setter].into_iter().flatten() {
            let ad = acc.data();
            let has_annotations = ad.annotations.get().is_some_and(|x| !x.is_empty());
            let status_differs = ad
                .status
                .get()
                .map(|s| (s.visibility, s.flags & sf::INLINE))
                != d.status.get().map(|s| (s.visibility, 0));
            if has_annotations || status_differs {
                annotations_into(ad.annotations.get().map(|a| &a[..]), indent + 1, out);
                pad(indent + 1, out);
                let _ = writeln!(
                    out,
                    "{} {}",
                    ad.status.get().map(|s| modifiers(*s)).unwrap_or_default(),
                    ad.id.name
                );
            }
        }
    }
}
