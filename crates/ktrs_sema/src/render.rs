//! Type rendering (`ConeTypeRendererForReadability`-like: fully qualified class names).

use std::fmt::Write;

use crate::types::{Projection, TypeId, TypeKind};

pub fn render_type(t: TypeId) -> String {
    let mut s = String::new();
    render_into(t, &mut s);
    s
}

fn render_into(t: TypeId, out: &mut String) {
    match t.kind() {
        TypeKind::Class { class, args, nullable } => {
            out.push_str(&class.as_fq_name().as_string());
            if !args.is_empty() {
                out.push('<');
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    render_projection(*a, out);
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
            out.push_str("ft<");
            render_into(*lower, out);
            out.push_str(", ");
            render_into(*upper, out);
            out.push('>');
        }
        TypeKind::DefinitelyNotNull { original } => {
            render_into(*original, out);
            out.push_str(" & Any");
        }
        TypeKind::Intersection { types, .. } => {
            out.push_str("it(");
            for (i, x) in types.iter().enumerate() {
                if i > 0 {
                    out.push_str(" & ");
                }
                render_into(*x, out);
            }
            out.push(')');
        }
        TypeKind::Captured { constructor, nullable } => {
            out.push_str("CapturedType(");
            render_projection(constructor.data().projection, out);
            out.push(')');
            if *nullable {
                out.push('?');
            }
        }
        TypeKind::TypeVariable { var, nullable } => {
            let _ = write!(out, "TypeVariable({})", var.0);
            if *nullable {
                out.push('?');
            }
        }
        TypeKind::Stub { var, nullable, .. } => {
            let _ = write!(out, "Stub({})", var.0);
            if *nullable {
                out.push('?');
            }
        }
        TypeKind::IntegerLiteral { lit, nullable } => {
            let _ = write!(out, "ILT: {}", lit.value);
            if *nullable {
                out.push('?');
            }
        }
        TypeKind::Error { kind, .. } => {
            let _ = write!(out, "ERROR CLASS: {:?}", kind);
        }
        TypeKind::Dynamic { .. } => out.push_str("dynamic"),
    }
}

fn render_projection(p: Projection, out: &mut String) {
    match p {
        Projection::Star => out.push('*'),
        Projection::Invariant(t) | Projection::Conflicting(t) => render_into(t, out),
        Projection::In(t) => {
            out.push_str("in ");
            render_into(t, out);
        }
        Projection::Out(t) => {
            out.push_str("out ");
            render_into(t, out);
        }
    }
}
