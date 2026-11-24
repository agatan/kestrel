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
use ktrs_sema::symbols::TypeParamOwner;
use ktrs_sema::types::{attr_flags, Projection, TypeId, TypeKind, TypeParamId};

/// `KtDiagnosticRenderers.CLASS_ID`: the fully qualified name.
pub fn class_id(id: ClassId) -> String {
    id.as_fq_name().as_string()
}

/// `RENDER_TYPE` of several arguments of one diagnostic: the adaptive context spans all of them
/// (`RenderingContext.of(a, b, ...)`).
pub fn render_types<const N: usize>(types: [TypeId; N]) -> [String; N] {
    let r = TypeRenderer::new(&types);
    types.map(|t| r.render(t))
}

/// `RENDER_TYPE` of a diagnostic with a single type argument.
pub fn render_type(t: TypeId) -> String {
    TypeRenderer::new(&[t]).render(t)
}

/// `FirDiagnosticRenderers.OPTIONAL_SENTENCE`: ` text.` (trimmed, with a final period), or
/// nothing for blank text.
pub fn optional_sentence(s: &str) -> String {
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    let mut out = format!(" {s}");
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// `KtDiagnosticRenderers.VISIBILITY`: `Visibility.externalDisplayName`.
pub fn visibility(v: ktrs_sema::hir::Visibility) -> &'static str {
    use ktrs_sema::hir::Visibility as V;
    match v {
        V::Public => "public",
        V::Protected | V::ProtectedAndPackage => "protected",
        V::Internal => "internal",
        V::Private => "private",
        // `PrivateToThis.internalDisplayName`, which its `externalDisplayName` returns.
        V::PrivateToThis => "private/*private to this*/",
        V::Local => "local",
        V::PackagePrivate => "package-private",
        V::Unknown => "unknown",
    }
}

/// `RENDER_TYPE` (adaptive, over the types of one diagnostic) or the plain
/// `ConeTypeRendererForReadability { ConeIdShortRenderer() }` of the symbol renderers.
pub struct TypeRenderer {
    /// `FirAdaptiveTypeRenderingKey`: ambiguous names qualified, type parameters with their
    /// owner.
    adaptive: bool,
    /// Class ids whose short name is shared by another class among the rendered types.
    ambiguous: Vec<ClassId>,
    /// Type parameters sharing a name with another type parameter (`#1`, `#2`).
    ambiguous_params: FxHashMap<TypeParamId, usize>,
}

impl TypeRenderer {
    /// The adaptive renderer for the types of one diagnostic (`RENDER_TYPE`).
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
        TypeRenderer { adaptive: true, ambiguous, ambiguous_params }
    }

    /// `ConeTypeRendererForReadability { ConeIdShortRenderer() }`: relative class names.
    pub fn short() -> TypeRenderer {
        TypeRenderer { adaptive: false, ambiguous: Vec::new(), ambiguous_params: FxHashMap::default() }
    }

    pub fn render(&self, t: TypeId) -> String {
        let mut s = String::new();
        self.render_into(t, &mut s);
        s
    }

    /// `FirRenderer.visitResolvedTypeRef`: `renderAsPossibleFunctionType` of a resolved type
    /// reference (declared types of the symbol renderers).
    pub fn render_type_ref(&self, t: TypeId) -> String {
        let mut s = String::new();
        match t.kind() {
            TypeKind::Class { class, args, nullable } if !args.is_empty() => match FunctionTypeKind::of_class_id(*class) {
                Some(kind) if !kind.is_reflect_type() => self.render_possible_function_type(t, kind, args, *nullable, &mut s),
                _ => self.render_into(t, &mut s),
            },
            _ => self.render_into(t, &mut s),
        }
        s
    }

    fn render_into(&self, t: TypeId, out: &mut String) {
        match t.kind() {
            TypeKind::Class { class, args, nullable } => {
                if is_function_class(*class) {
                    self.render_function_type(t, *class, args, *nullable, out);
                    return;
                }
                self.render_class(*class, args, out);
                if *nullable {
                    out.push('?');
                }
            }
            TypeKind::TypeParameter { param, nullable } => {
                out.push_str(param.name().as_str());
                if !self.adaptive {
                    if *nullable {
                        out.push('?');
                    }
                    return;
                }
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
            TypeKind::Flexible { lower, upper } => out.push_str(&self.render_flexible(*lower, *upper)),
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
            TypeKind::Error { delegated, kind, .. } => match delegated {
                Some(d) => {
                    out.push_str("uninferred ");
                    self.render_into(*d, out);
                }
                // `ConeTypeRendererForReadability.renderDiagnostic`.
                None => {
                    use ktrs_sema::types::ErrorKind;
                    let description = match kind.as_ref() {
                        ErrorKind::UnresolvedType(q) | ErrorKind::UnresolvedQualifier(q) => format!("Unresolved qualified name: {q}"),
                        ErrorKind::Uninferred(_) => "Cannot infer type".to_string(),
                        // `readableDescriptionAsTypeConstructor`, after the "uninferred " of
                        // `FirAdaptiveTypeRenderingKey` for every `ConeCannotInferTypeParameterType`.
                        ErrorKind::CannotInferTypeParameterType { parameter, .. } => {
                            out.push_str("uninferred ");
                            format!("Unknown type for type parameter {}", parameter.name())
                        }
                        ErrorKind::RecursionInImplicitTypes => "Recursive implicit type".to_string(),
                        // `ConeCannotInferValueParameterType.readableDescriptionAsTypeConstructor`.
                        ErrorKind::CannotInferValueParameterType { parameter, .. } => {
                            format!("Unknown type for value parameter {}", parameter.map_or("it".to_string(), |n| n.as_str().to_string()))
                        }
                        ErrorKind::CannotBeResolved(reason) | ErrorKind::Other(reason) => reason.to_string(),
                    };
                    out.push_str(&format!("??? ({description})"));
                }
            },
            TypeKind::Dynamic { .. } => out.push_str("dynamic"),
        }
    }

    /// `ConeTypeRendererForReadability.render(ConeFlexibleType)`.
    fn render_flexible(&self, lower: TypeId, upper: TypeId) -> String {
        let l = self.render(lower);
        let u = self.render(upper);
        if let Some(compact) = flexible_compact(&l, &u) {
            return compact;
        }
        if let TypeKind::DefinitelyNotNull { original } = lower.kind() {
            if let Some(compact) = flexible_compact(&self.render(*original), &u) {
                return compact;
            }
        }
        format!("({l}..{u})")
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

    /// `FirAdaptiveTypeRenderingKey.appendClassLikeTemplate`: the type arguments of an inner
    /// class of generic classes go to the classes that declare the parameters
    /// (`Baz<E, F, C, D, A, B>` is `Foo<A, B>.Bar<C, D>.Baz<E, F>`). `None` when the class has
    /// no outer type parameters to place.
    fn render_inner_class(&self, class: ClassId, args: &[Projection], out: &mut String) -> Option<()> {
        if !self.adaptive || args.is_empty() || !(class.is_nested() || class.is_local()) {
            return None;
        }
        let symbol = ktrs_sema::symbols::ClassSymbol::generic_nested(class)?;
        let parameters = &symbol.data().type_parameters;
        if parameters.len() != args.len() {
            return None;
        }
        // Innermost first: the class, then its containing classes.
        let mut chain = vec![class];
        while let Some(outer) = chain.last().and_then(|c| c.outer()) {
            chain.push(outer);
        }
        if chain.len() < 2 {
            return None;
        }
        let owned_by = |id: ClassId| {
            parameters.iter().filter(|p| matches!(p.data().owner.get(), Some(ktrs_sema::symbols::TypeParamOwner::Class(c)) if c.class_id() == id)).count()
        };
        // (first placeholder, number of own type arguments), innermost first.
        let mut ranges = Vec::with_capacity(chain.len());
        let mut next = 0;
        for (i, id) in chain.iter().enumerate() {
            // The outermost class of a local class also takes the type parameters captured
            // from the containing function.
            let count = if i + 1 == chain.len() && id.is_local() { args.len() - next } else { owned_by(*id) };
            ranges.push((next, count));
            next += count;
        }
        if next != args.len() || ranges[0].1 == args.len() {
            return None;
        }
        if self.ambiguous.contains(&class) {
            let pkg = class.package();
            out.push_str(&if pkg.is_root() { "<root>".to_string() } else { pkg.as_string() });
            out.push('.');
        }
        for (i, id) in chain.iter().enumerate().rev() {
            out.push_str(id.short_name().as_str());
            let (start, count) = ranges[i];
            if count != 0 {
                out.push('<');
                for (n, a) in args[start..start + count].iter().enumerate() {
                    if n > 0 {
                        out.push_str(", ");
                    }
                    self.render_projection(*a, out);
                }
                out.push('>');
            }
            if i != 0 {
                out.push('.');
            }
        }
        Some(())
    }

    fn render_class(&self, class: ClassId, args: &[Projection], out: &mut String) {
        if self.render_inner_class(class, args, out).is_some() {
            return;
        }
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
            Projection::Invariant(t) => self.render_into(t, out),
            Projection::Conflicting(t) => {
                out.push_str("CONFLICTING-PROJECTION ");
                self.render_into(t, out);
            }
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

    /// `ConeTypeRenderer.renderFunctionType`: `suspend R.(A, B) -> C` for the classes
    /// `kotlin.FunctionN` / `kotlin.coroutines.SuspendFunctionN`.
    fn render_function_type(&self, t: TypeId, class: ClassId, args: &[Projection], nullable: bool, out: &mut String) {
        if nullable {
            out.push('(');
        }
        if FunctionTypeKind::of_class_id(class) == Some(FunctionTypeKind::SuspendFunction) {
            out.push_str("suspend ");
        }
        let mut rest = args;
        let contexts = (t.attrs().context_function_type_params as usize).min(rest.len());
        if contexts > 0 {
            out.push_str("context(");
            for (i, c) in rest[..contexts].iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                self.render_projection(*c, out);
            }
            out.push_str(") ");
            rest = &rest[contexts..];
        }
        if t.attrs().flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0 {
            if let Some((receiver, tail)) = rest.split_first() {
                let parens = could_benefit_from_parenthesizing(*receiver);
                if parens {
                    out.push('(');
                }
                self.render_projection(*receiver, out);
                if parens {
                    out.push(')');
                }
                rest = tail;
            }
            out.push('.');
        }
        out.push('(');
        if let Some((ret, params)) = rest.split_last() {
            for (i, p) in params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                self.render_projection(*p, out);
            }
            out.push_str(") -> ");
            self.render_projection(*ret, out);
        } else {
            out.push_str(") -> ");
        }
        if nullable {
            out.push_str(")?");
        }
    }

    /// `ConeTypeRenderer.renderAsPossibleFunctionType` of a non-reflect function kind.
    fn render_possible_function_type(&self, t: TypeId, kind: FunctionTypeKind, args: &[Projection], nullable: bool, out: &mut String) {
        if nullable {
            out.push('(');
        }
        if kind == FunctionTypeKind::SuspendFunction {
            out.push_str("suspend ");
        }
        let mut regular = args;
        let contexts = t.attrs().context_function_type_params as usize;
        let mut context_params: &[Projection] = &[];
        if contexts > 0 && regular.len() > contexts {
            context_params = &regular[..contexts];
            regular = &regular[contexts..];
        }
        let mut receiver = None;
        if t.attrs().flags & attr_flags::EXTENSION_FUNCTION_TYPE != 0 && regular.len() >= 2 && regular[0] != Projection::Star {
            receiver = Some(regular[0]);
            regular = &regular[1..];
        }
        if !context_params.is_empty() {
            out.push_str("context(");
            for (i, c) in context_params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                self.render_projection(*c, out);
            }
            out.push_str(") ");
        }
        let (ret, params) = regular.split_last().expect("function type without a return type argument");
        if let Some(r) = receiver {
            self.render_projection(r, out);
            out.push('.');
        }
        out.push('(');
        for (i, p) in params.iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            self.render_projection(*p, out);
        }
        out.push_str(") -> ");
        self.render_projection(*ret, out);
        if nullable {
            out.push_str(")?");
        }
    }
}

/// `ClassId.isFunctionType` of `ConeTypeRenderer`: `kotlin.FunctionN` and
/// `kotlin.coroutines.SuspendFunctionN` (with a number).
fn is_function_class(class: ClassId) -> bool {
    let ids = ktrs_sema::standard::standard_class_ids();
    let package = class.package();
    let name = class.relative().as_string();
    let digits = |prefix: &str| name.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.parse::<u32>().is_ok());
    (package == ids.base_kotlin_package && digits("Function")) || (package == ids.base_coroutines_package && digits("SuspendFunction"))
}

/// `couldBenefitFromParenthesizing`: `(in T).() -> Unit`, `(T & Any).() -> Unit`,
/// `(() -> Unit).() -> Unit`.
fn could_benefit_from_parenthesizing(p: Projection) -> bool {
    match p {
        Projection::Invariant(t) => match t.kind() {
            TypeKind::DefinitelyNotNull { .. } => true,
            TypeKind::Class { class, nullable, .. } => is_function_class(*class) && !nullable,
            _ => false,
        },
        _ => true,
    }
}

/// `ConeTypeRendererForReadability.renderFlexibleTypeCompact`.
fn flexible_compact(lower: &str, upper: &str) -> Option<String> {
    if lower == upper.replace('?', "") {
        return Some(upper.replace('?', "!"));
    }
    if upper.ends_with('?') && format!("{lower}?") == upper {
        return Some(format!("{lower}!"));
    }
    if format!("({lower})?") == upper {
        return Some(format!("({lower})!"));
    }
    // `renderFlexibleMutabilityOrArrayElementVarianceType`.
    let collections = if lower.starts_with("kotlin.collections.") { "kotlin.collections." } else { "" };
    let kotlin = if lower.starts_with("kotlin.") { "kotlin." } else { "" };
    replace_prefixes(lower, &format!("{collections}Mutable"), upper, collections, &format!("{collections}(Mutable)"))
        .or_else(|| replace_prefixes(lower, &format!("{collections}MutableMap.MutableEntry"), upper, &format!("{collections}Map.Entry"), &format!("{collections}(Mutable)Map.(Mutable)Entry")))
        .or_else(|| replace_prefixes(lower, &format!("{kotlin}Array<"), upper, &format!("{kotlin}Array<out "), &format!("{kotlin}Array<(out) ")))
}

/// `replacePrefixesInTypeRepresentations`.
fn replace_prefixes(lower: &str, lower_prefix: &str, upper: &str, upper_prefix: &str, folded_prefix: &str) -> Option<String> {
    let (l, u) = (lower.strip_prefix(lower_prefix)?, upper.strip_prefix(upper_prefix)?);
    let folded = format!("{folded_prefix}{l}");
    if l == u {
        return Some(folded);
    }
    let differ_only_in_nullability = l == u.replace('?', "") || (u.ends_with('?') && format!("{l}?") == u) || format!("({l})?") == u;
    differ_only_in_nullability.then(|| format!("{folded}!"))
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

/// `TYPE_PARAMETER_OWNER_SYMBOL` of the owner of a type parameter.
fn type_parameter_owner(p: TypeParamId) -> String {
    use super::context::Sym;
    match p.data().owner.get() {
        Some(TypeParamOwner::Class(c)) | Some(TypeParamOwner::TypeAlias(c)) => super::symbol_renderer::type_parameter_owner(Sym::Class(*c)),
        Some(TypeParamOwner::Callable(c)) => super::symbol_renderer::type_parameter_owner(Sym::Callable(*c)),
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
        let string = ktrs_sema::class_id!("kotlin/String");
        let list = ktrs_sema::class_id!("kotlin/collections/List");
        let s = TypeId::class(string, Args::new(), false);
        let l = TypeId::class(list, smallvec::smallvec![Projection::Out(s)], true);
        let r = TypeRenderer::new(&[l]);
        assert_eq!(r.render(l), "List<out String>?");
        let other_string = TypeId::class(ktrs_sema::class_id!("foo/String"), Args::new(), false);
        let r = TypeRenderer::new(&[s, other_string]);
        assert_eq!(r.render(s), "kotlin.String");
        assert_eq!(r.render(other_string), "foo.String");
        let int = TypeId::class(ktrs_sema::class_id!("kotlin/Int"), Args::new(), false);
        let f = TypeId::class(standard_class_ids().function_n(1), smallvec::smallvec![Projection::Invariant(s), Projection::Invariant(int)], false);
        assert_eq!(TypeRenderer::new(&[f]).render(f), "(String) -> Int");
        let flex = TypeId::flexible(s, s.with_marked_nullable(true));
        assert_eq!(TypeRenderer::new(&[flex]).render(flex), "String!");
    }
}
