//! Diagnostic argument renderers.
//!
//! Port of compiler/fir/diagnostic-renderers/src/org/jetbrains/kotlin/fir/analysis/diagnostics/
//! {FirDiagnosticRenderers,FirAdaptiveTypeRenderingKey}.kt, compiler/fir/cones/src/org/jetbrains/
//! kotlin/fir/renderer/{ConeTypeRendererForReadability,ConeTypeRenderer}.kt and
//! compiler/frontend.common/src/org/jetbrains/kotlin/diagnostics/KtDiagnosticRenderers.kt from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! `RENDER_TYPE` renders class names by their short (relative) name, qualified with the package
//! when two different classes of the same diagnostic would render the same; type parameters get
//! the `(of <owner>)` suffix. The adaptive rendering context spans all types of one diagnostic,
//! hence [`TypeRenderer`] renders a set of types together.

use rustc_hash::FxHashMap;

use ktrs_sema::name::{ClassId, FqName};
use ktrs_sema::standard::FunctionTypeKind;
use ktrs_sema::symbols::{ClassLikeKind, TypeParamOwner};
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind, TypeParamId};

/// `KtDiagnosticRenderers.CLASS_ID`: the fully qualified name.
pub fn class_id(id: ClassId) -> String {
    id.as_fq_name().as_string()
}

/// Adaptive `RENDER_TYPE` over the types of one diagnostic.
pub struct TypeRenderer {
    /// Class ids whose short name is shared by another class among the rendered types.
    ambiguous: Vec<ClassId>,
    /// Type parameters sharing a name with another type parameter (`#1`, `#2`).
    ambiguous_params: FxHashMap<TypeParamId, usize>,
}

impl TypeRenderer {
    /// A renderer for the types of one diagnostic.
    pub fn new(types: &[TypeId]) -> TypeRenderer {
        let mut classes: Vec<ClassId> = Vec::new();
        let mut params: Vec<TypeParamId> = Vec::new();
        for t in types {
            collect(*t, &mut classes, &mut params);
        }
        let mut by_name: FxHashMap<FqName, Vec<ClassId>> = FxHashMap::default();
        for c in &classes {
            let v = by_name.entry(c.relative()).or_default();
            if !v.contains(c) {
                v.push(*c);
            }
        }
        let ambiguous = by_name.into_values().filter(|v| v.len() > 1).flatten().collect();
        let mut params_by_name: FxHashMap<ktrs_sema::name::Name, Vec<TypeParamId>> = FxHashMap::default();
        for p in &params {
            let v = params_by_name.entry(p.name()).or_default();
            if !v.contains(p) {
                v.push(*p);
            }
        }
        let mut ambiguous_params = FxHashMap::default();
        for v in params_by_name.into_values().filter(|v| v.len() > 1) {
            for (i, p) in v.into_iter().enumerate() {
                ambiguous_params.insert(p, i + 1);
            }
        }
        TypeRenderer { ambiguous, ambiguous_params }
    }

    pub fn render(&self, t: TypeId) -> String {
        let mut s = String::new();
        self.render_into(t, &mut s);
        s
    }

    fn render_into(&self, t: TypeId, out: &mut String) {
        match t.kind() {
            TypeKind::Class { class, args, nullable } => {
                if let Some(kind) = FunctionTypeKind::of_class_id(*class) {
                    if !kind.is_reflect_type() && !args.is_empty() {
                        self.render_function_type(t, kind, args, *nullable, out);
                        return;
                    }
                }
                self.render_class(*class, args, out);
                if *nullable {
                    out.push('?');
                }
            }
            TypeKind::TypeParameter { param, nullable } => {
                out.push_str(param.name().as_str());
                if let Some(i) = self.ambiguous_params.get(param) {
                    out.push('#');
                    out.push_str(&i.to_string());
                }
                if *nullable {
                    out.push('?');
                }
                out.push_str(" (of ");
                out.push_str(&type_parameter_owner(*param));
                out.push(')');
            }
            TypeKind::Flexible { lower, upper } => {
                let l = self.render(*lower);
                let u = self.render(*upper);
                if l == u.replace('?', "") {
                    out.push_str(&u.replace('?', "!"));
                } else if u.ends_with('?') && format!("{l}?") == u {
                    out.push_str(&l);
                    out.push('!');
                } else if format!("({l})?") == u {
                    out.push_str(&format!("({l})!"));
                } else {
                    out.push_str(&format!("({l}..{u})"));
                }
            }
            TypeKind::DefinitelyNotNull { original } => {
                self.render_into(*original, out);
                out.push_str(" & Any");
            }
            TypeKind::Intersection { types, .. } => {
                for (i, x) in types.iter().enumerate() {
                    if i > 0 {
                        out.push_str(" & ");
                    }
                    self.render_into(*x, out);
                }
            }
            TypeKind::Captured { constructor, nullable } => {
                out.push_str("CapturedType(");
                self.render_projection(constructor.data().projection, out);
                out.push(')');
                if *nullable {
                    out.push('?');
                }
            }
            TypeKind::TypeVariable { var, nullable } | TypeKind::Stub { var, nullable, .. } => {
                out.push_str(var.data().debug_name.as_str());
                if *nullable {
                    out.push('?');
                }
            }
            TypeKind::IntegerLiteral { lit, nullable } => {
                out.push_str(if lit.is_unsigned { "UInt" } else { "Int" });
                if *nullable {
                    out.push('?');
                }
            }
            TypeKind::Error { delegated, .. } => match delegated {
                Some(d) => {
                    out.push_str("uninferred ");
                    self.render_into(*d, out);
                }
                None => out.push_str("???"),
            },
            TypeKind::Dynamic { .. } => out.push_str("dynamic"),
        }
    }

    fn class_name(&self, class: ClassId) -> String {
        let rel = class.relative().as_string();
        if self.ambiguous.contains(&class) {
            let pkg = class.package();
            let pkg = if pkg.is_root() { "<root>".to_string() } else { pkg.as_string() };
            format!("{pkg}.{rel}")
        } else {
            rel
        }
    }

    fn render_class(&self, class: ClassId, args: &[Projection], out: &mut String) {
        out.push_str(&self.class_name(class));
        if !args.is_empty() {
            out.push('<');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                self.render_projection(*a, out);
            }
            out.push('>');
        }
    }

    fn render_projection(&self, p: Projection, out: &mut String) {
        match p {
            Projection::Star => out.push('*'),
            Projection::Invariant(t) | Projection::Conflicting(t) => self.render_into(t, out),
            Projection::In(t) => {
                out.push_str("in ");
                self.render_into(t, out);
            }
            Projection::Out(t) => {
                out.push_str("out ");
                self.render_into(t, out);
            }
        }
    }

    /// `ConeTypeRenderer.renderFunctionType`: `suspend R.(A, B) -> C`.
    fn render_function_type(&self, t: TypeId, kind: FunctionTypeKind, args: &[Projection], nullable: bool, out: &mut String) {
        let mut s = String::new();
        if kind == FunctionTypeKind::SuspendFunction {
            s.push_str("suspend ");
        }
        let is_extension = t.attrs().flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0;
        let context_count = t.attrs().context_function_type_params as usize;
        let (params, ret) = args.split_at(args.len() - 1);
        let (contexts, rest) = params.split_at(context_count.min(params.len()));
        if !contexts.is_empty() {
            s.push_str("context(");
            for (i, c) in contexts.iter().enumerate() {
                if i > 0 {
                    s.push_str(", ");
                }
                self.render_projection(*c, &mut s);
            }
            s.push_str(") ");
        }
        let rest = if is_extension && !rest.is_empty() {
            let receiver = rest[0];
            let mut r = String::new();
            self.render_projection(receiver, &mut r);
            let needs_parens = matches!(receiver.type_or_none().map(|x| x.kind()), Some(TypeKind::Class { class, .. }) if FunctionTypeKind::of_class_id(*class).is_some());
            if needs_parens {
                s.push('(');
                s.push_str(&r);
                s.push(')');
            } else {
                s.push_str(&r);
            }
            s.push('.');
            &rest[1..]
        } else {
            rest
        };
        s.push('(');
        for (i, p) in rest.iter().enumerate() {
            if i > 0 {
                s.push_str(", ");
            }
            self.render_projection(*p, &mut s);
        }
        s.push_str(") -> ");
        self.render_projection(ret[0], &mut s);
        if nullable {
            out.push('(');
            out.push_str(&s);
            out.push_str(")?");
        } else {
            out.push_str(&s);
        }
    }
}

fn collect(t: TypeId, classes: &mut Vec<ClassId>, params: &mut Vec<TypeParamId>) {
    match t.kind() {
        TypeKind::Class { class, args, .. } => {
            classes.push(*class);
            for a in args {
                if let Some(x) = a.type_or_none() {
                    collect(x, classes, params);
                }
            }
        }
        TypeKind::TypeParameter { param, .. } => params.push(*param),
        TypeKind::Flexible { lower, upper } | TypeKind::Dynamic { lower, upper } => {
            collect(*lower, classes, params);
            collect(*upper, classes, params);
        }
        TypeKind::DefinitelyNotNull { original } => collect(*original, classes, params),
        TypeKind::Intersection { types, .. } => types.iter().for_each(|x| collect(*x, classes, params)),
        TypeKind::Captured { constructor, .. } => {
            if let Some(x) = constructor.data().projection.type_or_none() {
                collect(x, classes, params);
            }
        }
        TypeKind::Error { delegated: Some(d), .. } => collect(*d, classes, params),
        _ => {}
    }
}

/// `TYPE_PARAMETER_OWNER_SYMBOL`: `class Name<T>` / `fun <T> name`.
fn type_parameter_owner(p: TypeParamId) -> String {
    match p.data().owner.get() {
        Some(TypeParamOwner::Class(c)) | Some(TypeParamOwner::TypeAlias(c)) => {
            let d = c.data();
            let keyword = match d.like {
                ClassLikeKind::TypeAlias => "typealias",
                ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Interface) => "interface",
                ClassLikeKind::Class(ktrs_sema::hir::ClassKind::Object) => "object",
                ClassLikeKind::Class(ktrs_sema::hir::ClassKind::EnumClass) => "enum class",
                ClassLikeKind::Class(ktrs_sema::hir::ClassKind::AnnotationClass) => "annotation class",
                _ => "class",
            };
            let local = if d.class_id.is_local() { "local " } else { "" };
            let params: Vec<&str> = d.type_parameters.iter().map(|t| t.name().as_str()).collect();
            if params.is_empty() {
                format!("{local}{keyword} {}", d.class_id.short_name().as_str())
            } else {
                format!("{local}{keyword} {}<{}>", d.class_id.short_name().as_str(), params.join(", "))
            }
        }
        Some(TypeParamOwner::Callable(c)) => {
            let d = c.data();
            let params: Vec<&str> = d.type_parameters.iter().map(|t| t.name().as_str()).collect();
            let keyword = match d.kind {
                ktrs_sema::symbols::CallableKind::Property => {
                    if d.status.get().is_some_and(|s| s.has(ktrs_sema::symbols::status_flags::IS_VAR)) {
                        "var"
                    } else {
                        "val"
                    }
                }
                _ => "fun",
            };
            let local = if matches!(d.origin, ktrs_sema::symbols::Origin::Local { .. }) { "local " } else { "" };
            if params.is_empty() {
                format!("{local}{keyword} {}", d.id.name.as_str())
            } else {
                format!("{local}{keyword} <{}> {}", params.join(", "), d.id.name.as_str())
            }
        }
        Some(TypeParamOwner::None) | None => "???".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ktrs_sema::standard::standard_class_ids;
    use ktrs_sema::types::Args;

    #[test]
    fn renders_classes_and_ambiguity() {
        let string = ClassId::from_string("kotlin/String");
        let list = ClassId::from_string("kotlin/collections/List");
        let s = TypeId::class(string, Args::new(), false);
        let l = TypeId::class(list, smallvec::smallvec![Projection::Out(s)], true);
        let r = TypeRenderer::new(&[l]);
        assert_eq!(r.render(l), "List<out String>?");
        let other_string = TypeId::class(ClassId::from_string("foo/String"), Args::new(), false);
        let r = TypeRenderer::new(&[s, other_string]);
        assert_eq!(r.render(s), "kotlin.String");
        assert_eq!(r.render(other_string), "foo.String");
        let int = TypeId::class(ClassId::from_string("kotlin/Int"), Args::new(), false);
        let f = TypeId::class(standard_class_ids().function_n(1), smallvec::smallvec![Projection::Invariant(s), Projection::Invariant(int)], false);
        assert_eq!(TypeRenderer::new(&[f]).render(f), "(String) -> Int");
        let flex = TypeId::flexible(s, s.with_marked_nullable(true));
        assert_eq!(TypeRenderer::new(&[flex]).render(flex), "String!");
    }
}
