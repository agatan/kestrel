//! Stable textual dump of the Java model (tests, debugging). Origins and source spans are left
//! out; type parameter references are rendered by name.

use std::fmt::Write;

use crate::model::*;

pub fn render_class(c: &JavaClass) -> String {
    let mut out = String::new();
    let mut flags = Vec::new();
    for (b, n) in [
        (c.is_interface, "interface"),
        (c.is_annotation_type, "annotation"),
        (c.is_enum, "enum"),
        (c.is_record, "record"),
        (c.is_value, "value"),
        (c.is_sealed, "sealed"),
        (c.is_deprecated_in_javadoc, "deprecated-doc"),
    ] {
        if b {
            flags.push(n);
        }
    }
    let _ = writeln!(
        out,
        "{}class {}{} [{}]",
        modifiers(&c.modifiers),
        c.class_id,
        type_parameters(&c.type_parameters),
        flags.join(" ")
    );
    annotations_line(&mut out, "  ", &c.annotations);
    for st in &c.supertypes {
        let _ = writeln!(out, "  super {}", classifier(st));
    }
    for p in &c.permitted_types {
        let _ = writeln!(out, "  permits {}", classifier(p));
    }
    let mut inner: Vec<_> = c.inner_class_names.iter().map(|n| n.as_str()).collect();
    inner.sort();
    if !inner.is_empty() {
        let _ = writeln!(out, "  inner {}", inner.join(", "));
    }
    for f in &c.fields {
        let _ = writeln!(out, "  {}", render_field(f));
    }
    for m in &c.constructors {
        let _ = writeln!(out, "  {}", render_constructor(m));
    }
    for m in &c.methods {
        let _ = writeln!(out, "  {}", render_method(m));
    }
    for rc in &c.record_components {
        let _ = writeln!(
            out,
            "  component {}{} {}: {}{}",
            annotations(&rc.annotations),
            modifiers(&rc.modifiers),
            rc.name,
            render_type(&rc.ty),
            if rc.is_vararg { " vararg" } else { "" }
        );
    }
    if c.has_default_constructor {
        let _ = writeln!(out, "  has-default-constructor");
    }
    out
}

pub fn render_field(f: &JavaField) -> String {
    format!(
        "{}{}field {}: {}{}{}{}",
        annotations(&f.annotations),
        modifiers(&f.modifiers),
        f.name,
        render_type(&f.ty),
        if f.is_enum_entry { " enum-entry" } else { "" },
        match &f.initializer_value {
            Some(v) => format!(" = {}", constant(v)),
            None => String::new(),
        },
        if f.is_deprecated_in_javadoc {
            " deprecated-doc"
        } else {
            ""
        },
    )
}

pub fn render_method(m: &JavaMethod) -> String {
    format!(
        "{}{}{}fun {}{}({}): {}{}{}",
        annotations(&m.annotations),
        modifiers(&m.modifiers),
        if m.is_native { "native " } else { "" },
        type_parameters(&m.type_parameters),
        m.name,
        parameters(&m.value_parameters),
        render_type(&m.return_type),
        match &m.annotation_parameter_default_value {
            Some(v) => format!(" default {}", argument_value(&v.value)),
            None => String::new(),
        },
        if m.is_deprecated_in_javadoc {
            " deprecated-doc"
        } else {
            ""
        },
    )
}

pub fn render_constructor(m: &JavaConstructor) -> String {
    format!(
        "{}{}constructor {}({}){}",
        annotations(&m.annotations),
        modifiers(&m.modifiers),
        type_parameters(&m.type_parameters),
        parameters(&m.value_parameters),
        if m.is_deprecated_in_javadoc {
            " deprecated-doc"
        } else {
            ""
        },
    )
}

fn parameters(ps: &[JavaValueParameter]) -> String {
    ps.iter()
        .map(|p| {
            format!(
                "{}{}: {}{}",
                annotations(&p.annotations),
                p.name.map_or("_".to_string(), |n| n.as_str().to_string()),
                render_type(&p.ty),
                if p.is_vararg { "..." } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn modifiers(m: &JavaModifiers) -> String {
    let mut s = format!("{:?} ", m.visibility).to_lowercase();
    if m.is_abstract {
        s.push_str("abstract ");
    }
    if m.is_static {
        s.push_str("static ");
    }
    if m.is_final {
        s.push_str("final ");
    }
    s
}

fn type_parameters(tps: &[JavaTypeParameter]) -> String {
    if tps.is_empty() {
        return String::new();
    }
    let items: Vec<String> = tps
        .iter()
        .map(|tp| {
            let bounds: Vec<String> = tp.upper_bounds.iter().map(classifier).collect();
            format!(
                "{}{}{}",
                annotations(&tp.annotations),
                tp.name,
                if bounds.is_empty() {
                    String::new()
                } else {
                    format!(" : {}", bounds.join(" & "))
                }
            )
        })
        .collect();
    format!("<{}>", items.join(", "))
}

pub fn render_type(t: &JavaType) -> String {
    match t {
        JavaType::Classifier(c) => classifier(c),
        JavaType::Primitive(p) => format!(
            "{}{}",
            annotations(&p.annotations),
            p.ty.map_or("void", |p| p.java_name())
        ),
        JavaType::Array(a) => format!(
            "{}{}[]",
            render_type(&a.component_type),
            annotations_suffix(&a.annotations)
        ),
        JavaType::Wildcard(w) => format!(
            "{}?{}",
            annotations(&w.annotations),
            match &w.bound {
                Some(b) => format!(
                    " {} {}",
                    if w.is_extends { "extends" } else { "super" },
                    render_type(b)
                ),
                None => String::new(),
            }
        ),
    }
}

fn classifier(c: &JavaClassifierType) -> String {
    let name = match c.classifier {
        JavaClassifier::Class(id) => id.to_string(),
        JavaClassifier::TypeParameter(r) => format!("^{}", r.name),
        JavaClassifier::Unresolved(fq) => format!("?{fq}"),
    };
    let args = if c.type_arguments.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            c.type_arguments
                .iter()
                .map(render_type)
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    format!(
        "{}{}{}{}",
        annotations(&c.annotations),
        name,
        args,
        if c.is_raw { "(raw)" } else { "" }
    )
}

fn annotations_line(out: &mut String, indent: &str, list: &[JavaAnnotation]) {
    for a in list {
        let _ = writeln!(out, "{indent}{}", annotation(a));
    }
}

fn annotations(list: &[JavaAnnotation]) -> String {
    list.iter().map(|a| format!("{} ", annotation(a))).collect()
}

fn annotations_suffix(list: &[JavaAnnotation]) -> String {
    list.iter().map(|a| format!(" {}", annotation(a))).collect()
}

pub fn annotation(a: &JavaAnnotation) -> String {
    let args: Vec<String> = a
        .arguments
        .iter()
        .map(|arg| match arg.name {
            Some(n) => format!("{n}={}", argument_value(&arg.value)),
            None => argument_value(&arg.value),
        })
        .collect();
    format!(
        "@{}{}",
        a.class_id.map_or("?".to_string(), |id| id.to_string()),
        if args.is_empty() {
            String::new()
        } else {
            format!("({})", args.join(", "))
        }
    )
}

fn argument_value(v: &JavaAnnotationArgumentValue) -> String {
    match v {
        JavaAnnotationArgumentValue::Literal(Some(c)) => constant(c),
        JavaAnnotationArgumentValue::Literal(None) => "null".into(),
        JavaAnnotationArgumentValue::Array(items) => {
            format!(
                "{{{}}}",
                items
                    .iter()
                    .map(|i| argument_value(&i.value))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
        JavaAnnotationArgumentValue::EnumValue {
            enum_class_id,
            entry_name,
        } => format!(
            "{}.{}",
            enum_class_id.map_or("?".to_string(), |id| id.to_string()),
            entry_name.map_or("?", |n| n.as_str())
        ),
        JavaAnnotationArgumentValue::ClassObject(t) => format!("{}::class", render_type(t)),
        JavaAnnotationArgumentValue::Annotation(a) => annotation(a),
        JavaAnnotationArgumentValue::Unknown => "<unknown>".into(),
    }
}

pub fn constant(c: &JavaConstant) -> String {
    match c {
        JavaConstant::Boolean(b) => b.to_string(),
        JavaConstant::Char(u) => format!("'\\u{u:04x}'"),
        JavaConstant::Byte(v) => format!("{v}b"),
        JavaConstant::Short(v) => format!("{v}s"),
        JavaConstant::Int(v) => v.to_string(),
        JavaConstant::Long(v) => format!("{v}L"),
        JavaConstant::Float(v) => format!("{v:?}f"),
        JavaConstant::Double(v) => format!("{v:?}"),
        JavaConstant::String(s) => format!("{s:?}"),
    }
}
