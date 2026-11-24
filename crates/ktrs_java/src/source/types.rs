//! Port of `compiler/java-direct/src/org/jetbrains/kotlin/java/direct/model/{JavaTypeOverAst.kt,
//! JavaAnnotationOverAst.kt}` and `JavaTypeResolver.recoverInheritedOuterTypeArguments` from the
//! Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.

use ktrs_sema::name::{ClassId, FqName, Name};
use rustc_hash::FxHashSet;

use super::constant;
use super::resolve::{self, Scope};
use crate::binary::context::top_level_class_id;
use crate::env::Env;
use crate::error::Result;
use crate::model::*;
use crate::session::JavaModelSession;
use crate::syntax::ast::{AnnotationAst, Expr, ParameterAst, TypeAst, TypeParameterAst, TypePart};

/// `createJavaType`. `member_annotations` are the TYPE_USE annotations of the declaration's
/// modifier list; they annotate the element type (JLS 9.7.4).
pub(crate) fn java_type(
    s: &JavaModelSession,
    scope: &Scope,
    ty: &TypeAst,
    member_annotations: &[JavaAnnotation],
) -> Result<JavaType> {
    Ok(match ty {
        TypeAst::Primitive {
            ty, annotations, ..
        } => {
            let mut all = member_annotations.to_vec();
            all.extend(self::annotations(s, scope, annotations)?);
            JavaType::Primitive(JavaPrimitiveType {
                ty: *ty,
                annotations: all.into(),
            })
        }
        TypeAst::Array {
            component,
            annotations,
        } => JavaType::Array(JavaArrayType {
            component_type: Box::new(java_type(s, scope, component, member_annotations)?),
            annotations: self::annotations(s, scope, annotations)?.into(),
        }),
        TypeAst::Wildcard {
            annotations, bound, ..
        } => {
            let mut all = member_annotations.to_vec();
            all.extend(self::annotations(s, scope, annotations)?);
            JavaType::Wildcard(JavaWildcardType {
                bound: match bound {
                    Some((_, b)) => Some(Box::new(java_type(s, scope, b, &[])?)),
                    None => None,
                },
                is_extends: !matches!(bound, Some((false, _))),
                annotations: all.into(),
            })
        }
        TypeAst::Class { parts, .. } => {
            JavaType::Classifier(classifier_type(s, scope, parts, member_annotations)?)
        }
    })
}

/// `JavaClassifierTypeOverAst`. Annotations in front of a qualified name bind to its leftmost
/// segment and are dropped; those in front of the last segment annotate the type.
fn classifier_type(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[TypePart],
    member_annotations: &[JavaAnnotation],
) -> Result<JavaClassifierType> {
    let names: Vec<Name> = parts.iter().map(|p| p.name.name).collect();
    let classifier = match resolve::resolve_classifier(s, scope, &names)? {
        Some(c) => c,
        None => JavaClassifier::Unresolved(FqName::from_segments(names.iter().copied())),
    };
    let mut annotations = member_annotations.to_vec();
    if let Some(last) = parts.last() {
        annotations.extend(self::annotations(s, scope, &last.annotations)?);
    }
    let arguments = type_arguments(s, scope, parts, &names, classifier)?;
    let is_raw = arguments.iter().any(Option::is_none);
    Ok(JavaClassifierType {
        classifier,
        type_arguments: if is_raw {
            Vec::new().into()
        } else {
            arguments.into_iter().flatten().collect()
        },
        is_raw,
        annotations: annotations.into(),
    })
}

fn args_of(s: &JavaModelSession, scope: &Scope, part: &TypePart) -> Result<Vec<JavaType>> {
    part.type_arguments
        .iter()
        .flatten()
        .map(|t| java_type(s, scope, t, &[]))
        .collect()
}

/// `computeTypeArguments`: own arguments, then the enclosing instances' ones (explicit, implicit
/// from the lexical scope, or recovered through supertypes); `None` marks a missing argument.
fn type_arguments(
    s: &JavaModelSession,
    scope: &Scope,
    parts: &[TypePart],
    names: &[Name],
    classifier: JavaClassifier,
) -> Result<Vec<Option<JavaType>>> {
    let explicit = args_of(s, scope, parts.last().expect("type has a name"))?;
    let class = match classifier {
        JavaClassifier::Class(id) => Some(id),
        _ => None,
    };
    let shape = match class {
        Some(id) => s.class_shape(id)?,
        None => None,
    };
    let own_count = shape.as_ref().map_or(0, |sh| sh.type_parameters.len());
    let mut own: Vec<Option<JavaType>> = if shape.is_some() && explicit.len() < own_count {
        vec![None; own_count]
    } else {
        explicit.into_iter().map(Some).collect()
    };
    if parts.len() > 1 {
        let mut outer_explicit = Vec::new();
        for p in parts[..parts.len() - 1].iter().rev() {
            outer_explicit.extend(args_of(s, scope, p)?);
        }
        if !outer_explicit.is_empty() {
            // Deviation from java-direct (which stops here): enclosing instances beyond the
            // written qualifier (`In<String>.Deep` inside `Outer<A>`) get their implicit
            // arguments, as in javac and PSI.
            let written = outer_explicit.len();
            own.extend(outer_explicit.into_iter().map(Some));
            if let JavaClassifier::Class(id) = classifier {
                let all = all_type_parameter_refs(s, id)?;
                for r in all.iter().skip(own_count + written) {
                    let TypeParameterOwner::Class(owner) = r.owner else {
                        unreachable!()
                    };
                    own.push(if is_in_scope_of_declaring_class(s, scope, owner)? {
                        Some(JavaType::Classifier(JavaClassifierType::new(
                            JavaClassifier::TypeParameter(*r),
                        )))
                    } else {
                        None
                    });
                }
            }
            return Ok(own);
        }
    }
    let (Some(id), Some(shape)) = (class, shape) else {
        return Ok(own);
    };
    if shape.is_static {
        return Ok(own);
    }
    let mut outer_type_parameters = Vec::new();
    let mut any_out_of_scope = false;
    let mut outer = id.outer();
    while let Some(o) = outer {
        let Some(os) = s.class_shape(o)? else { break };
        if !os.type_parameters.is_empty() {
            if !is_in_scope_of_declaring_class(s, scope, o)? {
                any_out_of_scope = true;
            }
            outer_type_parameters.extend(os.type_parameters.iter().map(|&name| {
                JavaTypeParameterRef {
                    owner: TypeParameterOwner::Class(o),
                    name,
                }
            }));
        }
        outer = if os.is_static { None } else { o.outer() };
    }
    if outer_type_parameters.is_empty() {
        return Ok(own);
    }
    // Naming the enclosing class opts out of its implicit arguments (`Outer.Inner` is raw even
    // inside `Outer`); a qualifier that merely inherits the inner class takes them from its
    // supertypes.
    let is_qualified = names.len() > 1;
    let qualified_by_declaring_outer = is_qualified
        && id
            .outer()
            .is_some_and(|o| o.short_name() == names[names.len() - 2]);
    if any_out_of_scope || is_qualified {
        if !qualified_by_declaring_outer {
            if let Some(recovered) = recover_inherited_outer_type_arguments(s, scope, id)? {
                own.extend(recovered.into_iter().map(Some));
                return Ok(own);
            }
        }
        own.extend(std::iter::repeat_n(None, outer_type_parameters.len()));
        return Ok(own);
    }
    own.extend(outer_type_parameters.into_iter().map(|r| {
        Some(JavaType::Classifier(JavaClassifierType::new(
            JavaClassifier::TypeParameter(r),
        )))
    }));
    Ok(own)
}

/// Whether the reference is written inside `declaring` (so its type parameters denote the
/// enclosing instance's ones).
fn is_in_scope_of_declaring_class(
    s: &JavaModelSession,
    scope: &Scope,
    declaring: ClassId,
) -> Result<bool> {
    let mut enclosing = scope.containing;
    while let Some(e) = enclosing {
        if e == declaring {
            return Ok(true);
        }
        if s.class_shape(e)?.is_none_or(|sh| sh.is_static) {
            return Ok(false);
        }
        enclosing = e.outer();
    }
    Ok(false)
}

/// The type parameters a class type's arguments are for: own, then outer classes' up to the
/// first static class.
fn all_type_parameter_refs(s: &JavaModelSession, id: ClassId) -> Result<Vec<JavaTypeParameterRef>> {
    let mut out = Vec::new();
    let mut current = Some(id);
    while let Some(c) = current {
        let Some(shape) = s.class_shape(c)? else {
            break;
        };
        out.extend(
            shape
                .type_parameters
                .iter()
                .map(|&name| JavaTypeParameterRef {
                    owner: TypeParameterOwner::Class(c),
                    name,
                }),
        );
        current = if shape.is_static { None } else { c.outer() };
    }
    Ok(out)
}

/// `recoverInheritedOuterTypeArguments`.
fn recover_inherited_outer_type_arguments(
    s: &JavaModelSession,
    scope: &Scope,
    inner: ClassId,
) -> Result<Option<Vec<JavaType>>> {
    let Some(outer) = inner.outer() else {
        return Ok(None);
    };
    let mut current = scope.containing;
    while let Some(inheriting) = current {
        if let Some(supertypes) = s.supertypes(inheriting)? {
            for st in supertypes.iter() {
                let mut visited = FxHashSet::default();
                if let Some(args) = find_type_args_in_hierarchy(s, st, outer, &mut visited)? {
                    let chain = declaration_chain(s, inheriting)?;
                    return Ok(Some(
                        args.into_iter()
                            .map(|a| within_declaration_chain(a, &chain))
                            .collect(),
                    ));
                }
            }
        }
        if s.class_shape(inheriting)?.is_none_or(|sh| sh.is_static) {
            break;
        }
        current = inheriting.outer();
    }
    Ok(None)
}

fn declaration_chain(s: &JavaModelSession, start: ClassId) -> Result<Vec<ClassId>> {
    let mut chain = Vec::new();
    let mut current = Some(start);
    while let Some(c) = current {
        chain.push(c);
        current = if s.class_shape(c)?.is_none_or(|sh| sh.is_static) {
            None
        } else {
            c.outer()
        };
    }
    Ok(chain)
}

/// A recovered type parameter outside the reference's declaration chain has no binding there:
/// it becomes an unbounded wildcard (`firBackedJavaType`).
fn within_declaration_chain(t: JavaType, chain: &[ClassId]) -> JavaType {
    if let JavaType::Classifier(JavaClassifierType {
        classifier: JavaClassifier::TypeParameter(r),
        ..
    }) = &t
    {
        let owner_class = match r.owner {
            TypeParameterOwner::Class(c) => c,
            TypeParameterOwner::Method { class, .. }
            | TypeParameterOwner::Constructor { class, .. } => class,
        };
        if !matches!(r.owner, TypeParameterOwner::Class(_)) || !chain.contains(&owner_class) {
            return JavaType::Wildcard(JavaWildcardType {
                bound: None,
                is_extends: true,
                annotations: Vec::new().into(),
            });
        }
    }
    t
}

fn find_type_args_in_hierarchy(
    s: &JavaModelSession,
    ty: &JavaClassifierType,
    target: ClassId,
    visited: &mut FxHashSet<ClassId>,
) -> Result<Option<Vec<JavaType>>> {
    let JavaClassifier::Class(id) = ty.classifier else {
        return Ok(None);
    };
    if id == target {
        return Ok(Some(ty.type_arguments.to_vec()));
    }
    if !visited.insert(id) {
        return Ok(None);
    }
    let Some(supertypes) = s.supertypes(id)? else {
        return Ok(None);
    };
    let params = if ty.type_arguments.is_empty() {
        Vec::new()
    } else {
        all_type_parameter_refs(s, id)?
    };
    for st in supertypes.iter() {
        let substituted = substitute_classifier(st, &params, &ty.type_arguments);
        if let Some(found) = find_type_args_in_hierarchy(s, &substituted, target, visited)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

fn substitute_classifier(
    t: &JavaClassifierType,
    params: &[JavaTypeParameterRef],
    args: &[JavaType],
) -> JavaClassifierType {
    JavaClassifierType {
        classifier: t.classifier,
        type_arguments: t
            .type_arguments
            .iter()
            .map(|a| substitute(a, params, args))
            .collect(),
        is_raw: t.is_raw,
        annotations: t.annotations.clone(),
    }
}

fn substitute(t: &JavaType, params: &[JavaTypeParameterRef], args: &[JavaType]) -> JavaType {
    match t {
        JavaType::Classifier(c) => {
            if let JavaClassifier::TypeParameter(r) = c.classifier {
                if let Some(i) = params.iter().position(|p| *p == r) {
                    if let Some(a) = args.get(i) {
                        return a.clone();
                    }
                }
            }
            JavaType::Classifier(substitute_classifier(c, params, args))
        }
        JavaType::Array(a) => JavaType::Array(JavaArrayType {
            component_type: Box::new(substitute(&a.component_type, params, args)),
            annotations: a.annotations.clone(),
        }),
        JavaType::Wildcard(w) => JavaType::Wildcard(JavaWildcardType {
            bound: w
                .bound
                .as_ref()
                .map(|b| Box::new(substitute(b, params, args))),
            is_extends: w.is_extends,
            annotations: w.annotations.clone(),
        }),
        JavaType::Primitive(_) => t.clone(),
    }
}

/// `computeTypeParameters`: bounds are resolved with all the declared type parameters in scope.
pub(crate) fn type_parameters(
    s: &JavaModelSession,
    scope: &Scope,
    tps: &[TypeParameterAst],
    owner: TypeParameterOwner,
) -> Result<Vec<JavaTypeParameter>> {
    let scope = scope.with_own_type_parameters(tps, owner);
    tps.iter()
        .map(|tp| {
            Ok(JavaTypeParameter {
                name: tp.name.name,
                upper_bounds: tp
                    .bounds
                    .iter()
                    .filter_map(|b| match java_type(s, &scope, b, &[]) {
                        Ok(JavaType::Classifier(c)) => Some(Ok(c)),
                        Ok(_) => None,
                        Err(e) => Some(Err(e)),
                    })
                    .collect::<Result<_>>()?,
                annotations: annotations(s, &scope, &tp.annotations)?.into(),
            })
        })
        .collect()
}

pub(crate) fn value_parameter(
    s: &JavaModelSession,
    scope: &Scope,
    p: &ParameterAst,
) -> Result<JavaValueParameter> {
    let annotations = annotations(s, scope, &p.modifiers.annotations)?;
    let type_use = type_use_only(s, &annotations)?;
    Ok(JavaValueParameter {
        name: Some(p.name.name),
        ty: java_type(s, scope, &p.ty, &type_use)?,
        annotations: annotations.into(),
        is_vararg: p.is_varargs,
        is_from_source: true,
        source: Some(p.span),
    })
}

/// Member annotations whose class declares `@Target(TYPE_USE)`; these also annotate the type.
pub(crate) fn type_use_only(
    s: &JavaModelSession,
    annotations: &[JavaAnnotation],
) -> Result<Vec<JavaAnnotation>> {
    let mut out = Vec::new();
    for a in annotations {
        if let Some(id) = a.class_id {
            if s.is_type_use_annotation(id)? {
                out.push(a.clone());
            }
        }
    }
    Ok(out)
}

pub(crate) fn annotations(
    s: &JavaModelSession,
    scope: &Scope,
    list: &[AnnotationAst],
) -> Result<Vec<JavaAnnotation>> {
    list.iter().map(|a| annotation(s, scope, a)).collect()
}

/// `JavaAnnotationOverAst`.
fn annotation(s: &JavaModelSession, scope: &Scope, a: &AnnotationAst) -> Result<JavaAnnotation> {
    let names: Vec<Name> = a.name.iter().map(|i| i.name).collect();
    let class_id = if names.is_empty() {
        // A nameless annotation (`@()`) has no class (`PsiAnnotation.qualifiedName == null`).
        None
    } else {
        Some(annotation_class_id(s, scope, &names)?)
    };
    let arguments = a
        .arguments
        .iter()
        .map(|arg| annotation_argument(s, scope, arg.name.map(|n| n.name), &arg.value))
        .collect::<Result<_>>()?;
    Ok(JavaAnnotation {
        class_id,
        arguments,
        is_freshly_supported_type_use: false,
    })
}

fn annotation_class_id(s: &JavaModelSession, scope: &Scope, names: &[Name]) -> Result<ClassId> {
    Ok(match resolve::resolve(s, scope, names)? {
        Some(id) => id,
        None if names.len() > 1 => {
            top_level_class_id(&FqName::from_segments(names.iter().copied()).as_string())
        }
        None => match scope
            .file
            .imports
            .simple
            .get(&names[0])
            .or_else(|| scope.file.imports.static_single.get(&names[0]))
        {
            Some(fq) => top_level_class_id(&fq.as_string()),
            None => ClassId::top_level(FqName::ROOT, names[0]),
        },
    })
}

/// `createAnnotationArgumentFromValue`.
pub(crate) fn annotation_argument(
    s: &JavaModelSession,
    scope: &Scope,
    name: Option<Name>,
    value: &Expr,
) -> Result<JavaAnnotationArgument> {
    let value = match value {
        Expr::Literal { kind, span } => JavaAnnotationArgumentValue::Literal(constant::literal(
            *kind,
            &scope.file.text[span.start as usize..span.end as usize],
        )),
        Expr::ArrayInit(items) => JavaAnnotationArgumentValue::Array(
            items
                .iter()
                .map(|i| annotation_argument(s, scope, None, i))
                .collect::<Result<_>>()?,
        ),
        Expr::Name(parts) => {
            // A constant (Java `static final` or Kotlin `const val`) or else an enum entry.
            match resolve::evaluate_constant(s, scope, value)? {
                Some(c) => JavaAnnotationArgumentValue::Literal(Some(c)),
                None => enum_value(s, scope, parts.iter().map(|p| p.name).collect())?,
            }
        }
        Expr::ClassLiteral(t) => {
            JavaAnnotationArgumentValue::ClassObject(java_type(s, scope, t, &[])?)
        }
        Expr::Annotation(a) => {
            JavaAnnotationArgumentValue::Annotation(Box::new(annotation(s, scope, a)?))
        }
        Expr::Unary(..)
        | Expr::Binary { .. }
        | Expr::Paren(_)
        | Expr::Cast(..)
        | Expr::Conditional(..) => {
            JavaAnnotationArgumentValue::Literal(resolve::evaluate_constant(s, scope, value)?)
        }
        Expr::Other => JavaAnnotationArgumentValue::Unknown,
    };
    Ok(JavaAnnotationArgument { name, value })
}

/// `JavaEnumValueAnnotationArgumentOverAst`.
fn enum_value(
    s: &JavaModelSession,
    scope: &Scope,
    parts: Vec<Name>,
) -> Result<JavaAnnotationArgumentValue> {
    let (class_parts, entry): (Vec<Name>, Name) = if parts.len() > 1 {
        (parts[..parts.len() - 1].to_vec(), parts[parts.len() - 1])
    } else {
        match scope
            .file
            .imports
            .static_single
            .get(&parts[0])
            .and_then(|fq| Some((fq.parent()?, fq.short_name())))
        {
            Some((class, member)) if !class.is_root() => (class.segments(), member),
            _ => {
                // Deviation from java-direct (single static imports only): a static on-demand
                // import also names the enum (as in javac and PSI), e.g. JDK's
                // `import static java.lang.annotation.ElementType.*; @Target(METHOD)`.
                let enum_class_id = resolve::static_star_field_owner(s, scope, parts[0])?;
                return Ok(JavaAnnotationArgumentValue::EnumValue {
                    enum_class_id,
                    entry_name: Some(parts[0]),
                });
            }
        }
    };
    let enum_class_id = match resolve::resolve(s, scope, &class_parts)? {
        Some(id) => Some(id),
        // A static import that does not resolve gives no class (PSI: no qualifier).
        None if parts.len() == 1 => None,
        // An unresolved class named by a single-type import has the imported name (`import
        // kotlin.DeprecationLevel; ... DeprecationLevel.HIDDEN` with the Kotlin built-ins and no
        // class file), as an unresolved classifier's qualified name; else the written one.
        None => {
            let imported = scope.file.imports.simple.get(&class_parts[0]).map(|fq| {
                FqName::from_segments(fq.segments().into_iter().chain(class_parts[1..].iter().copied()))
            });
            Some(top_level_class_id(
                &imported.unwrap_or_else(|| FqName::from_segments(class_parts.iter().copied())).as_string(),
            ))
        }
    };
    Ok(JavaAnnotationArgumentValue::EnumValue {
        enum_class_id,
        entry_name: Some(entry),
    })
}
