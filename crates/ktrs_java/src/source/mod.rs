//! Java source producer of the Java model. Port of `compiler/java-direct/src/org/jetbrains/kotlin/java/direct/`
//! (`model/*OverAst.kt`, `resolution/JavaScopeContext.kt`, `JavaResolutionContext.kt`,
//! `JavaImportResolver.kt`, `util/utils.kt`) from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust over this crate's own syntax tree; models are built eagerly per class.

pub(crate) mod constant;
mod resolve;
mod types;

use std::sync::Arc;

use ktrs_sema::name::{ClassId, FqName, Name};
use rustc_hash::FxHashMap;

use crate::env::{ClassShape, Env};
use crate::error::Result;
use crate::model::*;
use crate::session::JavaModelSession;
use crate::syntax::ast::*;
use crate::syntax::lexer::translate_unicode_escapes;
use crate::syntax::parse_compilation_unit;

pub(crate) use self::resolve::Scope;

/// `JavaImports` (java-direct `JavaImportResolver`).
#[derive(Debug, Default)]
pub(crate) struct Imports {
    /// First occurrence wins (PSI semantics).
    pub simple: FxHashMap<Name, FqName>,
    pub static_single: FxHashMap<Name, FqName>,
    pub type_star: Vec<FqName>,
    pub static_star: Vec<FqName>,
    pub modules: Vec<String>,
}

/// A parsed Java source file.
#[derive(Debug)]
pub struct ParsedFile {
    pub file: SourceFileId,
    /// The text the spans refer to (after Unicode escape translation, JLS 3.3).
    pub text: Arc<str>,
    pub unit: CompilationUnit,
    pub package: FqName,
    pub(crate) imports: Imports,
}

impl ParsedFile {
    pub fn parse(file: SourceFileId, text: Arc<str>) -> ParsedFile {
        let text = match translate_unicode_escapes(&text) {
            Some(t) => Arc::from(t),
            None => text,
        };
        let unit = parse_compilation_unit(&text);
        let package = unit
            .package
            .as_ref()
            .map(|p| FqName::from_segments(p.name.iter().map(|i| i.name)))
            .unwrap_or(FqName::ROOT);
        let mut imports = Imports::default();
        for i in &unit.imports {
            let fq = FqName::from_segments(i.name.iter().map(|n| n.name));
            match (i.kind, i.on_demand) {
                (ImportKind::Type, false) => {
                    imports.simple.entry(fq.short_name()).or_insert(fq);
                }
                (ImportKind::Type, true) => imports.type_star.push(fq),
                (ImportKind::Static, false) => {
                    imports.static_single.entry(fq.short_name()).or_insert(fq);
                }
                (ImportKind::Static, true) => imports.static_star.push(fq),
                (ImportKind::Module, _) => imports.modules.push(fq.as_string()),
            }
        }
        ParsedFile {
            file,
            text,
            unit,
            package,
            imports,
        }
    }

    pub fn top_level_type(&self, name: Name) -> Option<&TypeDecl> {
        self.unit.types.iter().find(|t| t.name.name == name)
    }
}

/// A class declared in a source file: the file and the path of type declarations to it.
#[derive(Clone, Debug)]
pub(crate) struct SourceClassRef {
    pub file: Arc<ParsedFile>,
    /// Index into `unit.types`, then member indices of nested type declarations.
    path: Vec<u32>,
    pub id: ClassId,
}

impl SourceClassRef {
    pub fn find(file: Arc<ParsedFile>, relative: &[Name]) -> Option<SourceClassRef> {
        let top = file
            .unit
            .types
            .iter()
            .position(|t| t.name.name == relative[0])?;
        let mut path = vec![top as u32];
        let mut decl = &file.unit.types[top];
        for &n in &relative[1..] {
            let i = decl
                .members
                .iter()
                .position(|m| matches!(m, Member::Type(t) if t.name.name == n))?;
            path.push(i as u32);
            let Member::Type(t) = &decl.members[i] else {
                unreachable!()
            };
            decl = t;
        }
        let id = ClassId::new(
            file.package,
            FqName::from_segments(relative.iter().copied()),
            false,
        );
        Some(SourceClassRef { file, path, id })
    }

    pub fn decl(&self) -> &TypeDecl {
        let mut decl = &self.file.unit.types[self.path[0] as usize];
        for &i in &self.path[1..] {
            let Member::Type(t) = &decl.members[i as usize] else {
                unreachable!("path points at a type")
            };
            decl = t;
        }
        decl
    }

    pub fn outer(&self) -> Option<SourceClassRef> {
        (self.path.len() > 1).then(|| SourceClassRef {
            file: self.file.clone(),
            path: self.path[..self.path.len() - 1].to_vec(),
            id: self
                .id
                .outer()
                .expect("nested source class has an outer id"),
        })
    }

    fn nested(&self, member_index: usize, name: Name) -> SourceClassRef {
        let mut path = self.path.clone();
        path.push(member_index as u32);
        SourceClassRef {
            file: self.file.clone(),
            path,
            id: self.id.nested(name),
        }
    }
}

/// `JavaClassOverAst.isStatic`.
fn class_is_static(decl: &TypeDecl, outer: Option<&TypeDecl>) -> bool {
    decl.modifiers.has(modifier::STATIC)
        || (outer.is_some()
            && matches!(
                decl.kind,
                TypeDeclKind::Interface
                    | TypeDeclKind::Annotation
                    | TypeDeclKind::Enum
                    | TypeDeclKind::Record
            ))
        || outer.is_some_and(|o| o.is_interface())
}

/// `JavaClassOverAst.visibility`.
fn class_visibility(decl: &TypeDecl, outer: Option<&TypeDecl>, is_static: bool) -> JavaVisibility {
    let m = &decl.modifiers;
    if outer.is_some_and(|o| o.is_interface()) || m.has(modifier::PUBLIC) {
        JavaVisibility::Public
    } else if m.has(modifier::PROTECTED) {
        if is_static {
            JavaVisibility::ProtectedStatic
        } else {
            JavaVisibility::ProtectedAndPackage
        }
    } else if m.has(modifier::PRIVATE) {
        JavaVisibility::Private
    } else {
        JavaVisibility::Package
    }
}

pub(crate) fn class_shape(r: &SourceClassRef) -> ClassShape {
    let decl = r.decl();
    let outer = r.outer();
    let outer_decl = outer.as_ref().map(|o| o.decl());
    let is_static = class_is_static(decl, outer_decl);
    ClassShape {
        type_parameters: decl.type_parameters.iter().map(|tp| tp.name.name).collect(),
        is_static,
        is_interface: decl.is_interface(),
        visibility: class_visibility(decl, outer_decl, is_static),
    }
}

pub(crate) fn declares_field(r: &SourceClassRef, name: Name) -> bool {
    r.decl().members.iter().any(|m| match m {
        Member::Field(f) => f.name.name == name,
        Member::EnumConstant(c) => c.name.name == name,
        _ => false,
    })
}

/// `JavaMethodOverAst.isAbstract`.
fn method_is_abstract(m: &MethodDecl, in_interface: bool) -> bool {
    m.modifiers.has(modifier::ABSTRACT)
        || (in_interface
            && !m.modifiers.has(modifier::DEFAULT)
            && !m.modifiers.has(modifier::STATIC)
            && !m.modifiers.has(modifier::PRIVATE))
}

fn methods_of(decl: &TypeDecl) -> impl Iterator<Item = &MethodDecl> {
    decl.members.iter().filter_map(|m| match m {
        Member::Method(m) => Some(m),
        _ => None,
    })
}

/// `JavaMemberOverAst.visibility` (methods, record components).
fn member_visibility(m: &Modifiers, in_interface: bool) -> JavaVisibility {
    if m.has(modifier::PRIVATE) {
        JavaVisibility::Private
    } else if in_interface || m.has(modifier::PUBLIC) {
        JavaVisibility::Public
    } else if m.has(modifier::PROTECTED) {
        if m.has(modifier::STATIC) {
            JavaVisibility::ProtectedStatic
        } else {
            JavaVisibility::ProtectedAndPackage
        }
    } else {
        JavaVisibility::Package
    }
}

fn java_lang(name: &str) -> ClassId {
    ClassId::top_level(FqName::parse("java.lang"), Name::new(name))
}

/// `ImplicitSupertypeForJavaDirect` / `EnumSupertypeForJavaDirect`: resolved by existence only.
fn implicit_supertype(s: &JavaModelSession, id: ClassId) -> Result<JavaClassifierType> {
    let classifier = if s.class_exists(id)? {
        JavaClassifier::Class(id)
    } else {
        JavaClassifier::Unresolved(id.as_fq_name())
    };
    Ok(JavaClassifierType::new(classifier))
}

/// `JavaClassOverAst.supertypes`.
pub(crate) fn compute_supertypes(
    s: &JavaModelSession,
    r: &SourceClassRef,
) -> Result<Vec<JavaClassifierType>> {
    let decl = r.decl();
    let scope = Scope::supertype_scope(r);
    let mut result = Vec::new();
    match decl.kind {
        TypeDeclKind::Enum => {
            let mut enum_type = implicit_supertype(s, java_lang("Enum"))?;
            enum_type
                .type_arguments
                .push(JavaType::Classifier(JavaClassifierType::new(
                    JavaClassifier::Class(r.id),
                )));
            result.push(enum_type);
        }
        TypeDeclKind::Annotation => result.push(implicit_supertype(
            s,
            ClassId::from_string("java/lang/annotation/Annotation"),
        )?),
        TypeDeclKind::Record => result.push(implicit_supertype(s, java_lang("Record"))?),
        _ => {}
    }
    for t in &decl.extends {
        if let JavaType::Classifier(c) = types::java_type(s, &scope, t, &[])? {
            result.push(c);
        }
    }
    if result.is_empty() && !decl.is_interface() && r.id != java_lang("Object") {
        result.push(implicit_supertype(s, java_lang("Object"))?);
    }
    for t in &decl.implements {
        if let JavaType::Classifier(c) = types::java_type(s, &scope, t, &[])? {
            result.push(c);
        }
    }
    Ok(result)
}

/// Supertype references of a class as written (implicit ones as class ids), for java-direct's
/// syntactic `directSupertypeRefNames` walk.
pub(crate) enum SupertypeRef<'a> {
    Implicit(ClassId),
    Written(&'a TypeAst),
}

pub(crate) fn supertype_refs(decl: &TypeDecl) -> Vec<SupertypeRef<'_>> {
    let mut out = Vec::new();
    match decl.kind {
        TypeDeclKind::Enum => out.push(SupertypeRef::Implicit(java_lang("Enum"))),
        TypeDeclKind::Annotation => out.push(SupertypeRef::Implicit(ClassId::from_string(
            "java/lang/annotation/Annotation",
        ))),
        TypeDeclKind::Record => out.push(SupertypeRef::Implicit(java_lang("Record"))),
        _ => {}
    }
    out.extend(decl.extends.iter().map(SupertypeRef::Written));
    if out.is_empty() && !decl.is_interface() {
        out.push(SupertypeRef::Implicit(java_lang("Object")));
    }
    out.extend(decl.implements.iter().map(SupertypeRef::Written));
    out
}

/// `JavaFieldOverAst.initializerValue` for a field of class `r` (used across classes).
pub(crate) fn field_constant_value(
    s: &JavaModelSession,
    r: &SourceClassRef,
    name: Name,
) -> Result<Option<JavaConstant>> {
    let decl = r.decl();
    let Some(field) = decl.members.iter().find_map(|m| match m {
        Member::Field(f) if f.name.name == name => Some(f),
        _ => None,
    }) else {
        return Ok(None);
    };
    let scope = Scope::member_scope(r);
    let ty = types::java_type(s, &scope, &field.ty, &[])?;
    field_initializer_value(s, &scope, field, decl.is_interface(), &ty)
}

fn field_initializer_value(
    s: &JavaModelSession,
    scope: &Scope,
    field: &FieldDecl,
    in_interface: bool,
    ty: &JavaType,
) -> Result<Option<JavaConstant>> {
    let Some(init) = &field.initializer else {
        return Ok(None);
    };
    if !(in_interface || field.modifiers.has(modifier::FINAL)) {
        return Ok(None);
    }
    let primitive = match ty {
        JavaType::Primitive(JavaPrimitiveType { ty: Some(p), .. }) => Some(*p),
        JavaType::Classifier(c) if is_string(c) => None,
        _ => return Ok(None),
    };
    let Some(v) = resolve::evaluate_constant(s, scope, init)? else {
        return Ok(None);
    };
    Ok(constant::coerce_to_field_type(v, primitive))
}

fn is_string(c: &JavaClassifierType) -> bool {
    match c.classifier {
        JavaClassifier::Class(id) => id == java_lang("String"),
        JavaClassifier::Unresolved(fq) => {
            fq.as_string() == "String" || fq.as_string() == "java.lang.String"
        }
        JavaClassifier::TypeParameter(_) => false,
    }
}

fn span(s: SourceSpan) -> Option<SourceSpan> {
    Some(s)
}

/// Annotations of a `package-info.java` package declaration, resolved in the file's scope.
pub(crate) fn package_annotations(
    s: &JavaModelSession,
    file: Arc<ParsedFile>,
    annotations: &[crate::syntax::ast::AnnotationAst],
) -> Result<Vec<JavaAnnotation>> {
    types::annotations(s, &Scope::file_scope(file), annotations)
}

/// `JavaClassOverAst.annotations` alone.
pub(crate) fn class_annotations(
    s: &JavaModelSession,
    r: &SourceClassRef,
) -> Result<Vec<JavaAnnotation>> {
    types::annotations(
        s,
        &Scope::class_resolution_scope(r),
        &r.decl().modifiers.annotations,
    )
}

/// `JavaClassOverAst` and its members.
pub(crate) fn build_class(s: &JavaModelSession, r: &SourceClassRef) -> Result<JavaClass> {
    let decl = r.decl();
    let outer = r.outer();
    let outer_decl = outer.as_ref().map(|o| o.decl());
    let class_scope = Scope::class_resolution_scope(r);
    let member_scope = Scope::member_scope(r);
    let is_interface = decl.is_interface();
    let is_enum = decl.kind == TypeDeclKind::Enum;
    let is_record = decl.kind == TypeDeclKind::Record;
    let is_annotation_type = decl.kind == TypeDeclKind::Annotation;
    let is_value = decl.modifiers.has(modifier::VALUE);
    let any_abstract_method =
        methods_of(decl).any(|m| m.return_type.is_some() && method_is_abstract(m, is_interface));
    let is_static = class_is_static(decl, outer_decl);
    let modifiers = JavaModifiers {
        visibility: class_visibility(decl, outer_decl, is_static),
        is_abstract: decl.modifiers.has(modifier::ABSTRACT)
            || is_interface
            || ((is_annotation_type || is_enum) && any_abstract_method),
        is_static,
        is_final: (is_enum && !any_abstract_method)
            || is_record
            || is_value
            || decl.modifiers.has(modifier::FINAL),
    };

    let type_parameters = types::type_parameters(
        s,
        &class_scope,
        &decl.type_parameters,
        TypeParameterOwner::Class(r.id),
    )?;
    let supertypes = match s.supertypes(r.id)? {
        Some(st) => st.to_vec(),
        // Cycle: compute without the guard's cache (the class is its own ancestor).
        None => compute_supertypes(s, r)?,
    };
    let annotations = types::annotations(s, &class_scope, &decl.modifiers.annotations)?;

    let is_sealed = decl.modifiers.has(modifier::SEALED);
    let permitted_types = match &decl.permits {
        Some(list) => list
            .iter()
            .filter_map(
                |t| match types::java_type(s, &Scope::supertype_scope(r), t, &[]) {
                    Ok(JavaType::Classifier(c)) => Some(Ok(c)),
                    Ok(_) => None,
                    Err(e) => Some(Err(e)),
                },
            )
            .collect::<Result<Vec<_>>>()?,
        None if is_sealed => implicit_permitted_types(s, r)?,
        None => Vec::new(),
    };

    let mut fields = Vec::new();
    let mut methods = Vec::new();
    let mut constructors = Vec::new();
    let mut inner_class_names = Vec::new();
    for member in &decl.members {
        match member {
            Member::Type(t) => inner_class_names.push(t.name.name),
            Member::EnumConstant(c) => fields.push(JavaField {
                name: c.name.name,
                modifiers: JavaModifiers {
                    visibility: JavaVisibility::Public,
                    is_abstract: false,
                    is_static: true,
                    is_final: true,
                },
                annotations: types::annotations(s, &member_scope, &c.modifiers.annotations)?.into(),
                is_deprecated_in_javadoc: c.modifiers.deprecated_doc,
                is_enum_entry: true,
                ty: JavaType::Classifier(JavaClassifierType::new(JavaClassifier::Class(r.id))),
                initializer_value: None,
                has_constant_not_null_initializer: false,
                has_initializer: false,
                source: span(c.span),
            }),
            Member::Field(f) => {
                let m = &f.modifiers;
                let annotations = types::annotations(s, &member_scope, &m.annotations)?;
                let type_use = types::type_use_only(s, &annotations)?;
                let ty = types::java_type(s, &member_scope, &f.ty, &type_use)?;
                let is_static = is_interface || m.has(modifier::STATIC);
                let initializer_value =
                    field_initializer_value(s, &member_scope, f, is_interface, &ty)?;
                fields.push(JavaField {
                    name: f.name.name,
                    modifiers: JavaModifiers {
                        visibility: if is_interface || m.has(modifier::PUBLIC) {
                            JavaVisibility::Public
                        } else if m.has(modifier::PROTECTED) {
                            if is_static {
                                JavaVisibility::ProtectedStatic
                            } else {
                                JavaVisibility::ProtectedAndPackage
                            }
                        } else if m.has(modifier::PRIVATE) {
                            JavaVisibility::Private
                        } else {
                            JavaVisibility::Package
                        },
                        is_abstract: m.has(modifier::ABSTRACT),
                        is_static,
                        is_final: is_interface || m.has(modifier::FINAL),
                    },
                    annotations: annotations.into(),
                    is_deprecated_in_javadoc: m.deprecated_doc,
                    is_enum_entry: false,
                    has_constant_not_null_initializer: initializer_value.is_some(),
                    initializer_value,
                    has_initializer: f.initializer.is_some(),
                    ty,
                    source: span(f.span),
                });
            }
            Member::Method(m) => {
                let owner = if m.return_type.is_some() {
                    TypeParameterOwner::Method {
                        class: r.id,
                        index: methods.len() as u32,
                    }
                } else {
                    TypeParameterOwner::Constructor {
                        class: r.id,
                        index: constructors.len() as u32,
                    }
                };
                let type_parameters =
                    types::type_parameters(s, &member_scope, &m.type_parameters, owner)?;
                let method_scope = member_scope.with_own_type_parameters(&m.type_parameters, owner);
                let annotations = types::annotations(s, &method_scope, &m.modifiers.annotations)?;
                let value_parameters = m
                    .parameters
                    .iter()
                    .map(|p| types::value_parameter(s, &method_scope, p))
                    .collect::<Result<Vec<_>>>()?;
                match &m.return_type {
                    Some(rt) => {
                        let type_use = types::type_use_only(s, &annotations)?;
                        let return_type = types::java_type(s, &method_scope, rt, &type_use)?;
                        let annotation_parameter_default_value =
                            match (&m.default_value, is_annotation_type) {
                                (Some(v), true) => {
                                    Some(types::annotation_argument(s, &method_scope, None, v)?)
                                }
                                _ => None,
                            };
                        methods.push(JavaMethod {
                            name: m.name.name,
                            modifiers: JavaModifiers {
                                visibility: member_visibility(&m.modifiers, is_interface),
                                is_abstract: method_is_abstract(m, is_interface),
                                is_static: m.modifiers.has(modifier::STATIC),
                                is_final: m.modifiers.has(modifier::FINAL),
                            },
                            is_native: m.modifiers.has(modifier::NATIVE),
                            annotations: annotations.into(),
                            is_deprecated_in_javadoc: m.modifiers.deprecated_doc,
                            type_parameters: type_parameters.into(),
                            value_parameters: value_parameters.into(),
                            return_type,
                            annotation_parameter_default_value,
                            source: span(m.span),
                        });
                    }
                    None => constructors.push(JavaConstructor {
                        modifiers: JavaModifiers {
                            visibility: if is_enum {
                                JavaVisibility::Private
                            } else {
                                member_visibility(&m.modifiers, is_interface)
                            },
                            is_abstract: false,
                            is_static: false,
                            is_final: true,
                        },
                        annotations: annotations.into(),
                        is_deprecated_in_javadoc: m.modifiers.deprecated_doc,
                        type_parameters: type_parameters.into(),
                        value_parameters: value_parameters.into(),
                        source: span(m.span),
                    }),
                }
            }
        }
    }

    let record_components = decl
        .record_components
        .iter()
        .map(|p| {
            let annotations = types::annotations(s, &member_scope, &p.modifiers.annotations)?;
            let type_use = types::type_use_only(s, &annotations)?;
            Ok(JavaRecordComponent {
                name: p.name.name,
                modifiers: JavaModifiers {
                    visibility: member_visibility(&p.modifiers, is_interface),
                    is_abstract: p.modifiers.has(modifier::ABSTRACT),
                    is_static: p.modifiers.has(modifier::STATIC),
                    is_final: p.modifiers.has(modifier::FINAL),
                },
                annotations: annotations.into(),
                ty: types::java_type(s, &member_scope, &p.ty, &type_use)?,
                is_vararg: p.is_varargs,
                source: span(p.span),
            })
        })
        .collect::<Result<Vec<_>>>()?;

    Ok(JavaClass {
        class_id: r.id,
        origin: JavaClassOrigin::Source {
            file: r.file.file,
            span: decl.span,
        },
        modifiers,
        annotations: annotations.into(),
        is_deprecated_in_javadoc: decl.modifiers.deprecated_doc,
        type_parameters: type_parameters.into(),
        supertypes: supertypes.into(),
        inner_class_names: inner_class_names.into(),
        is_interface,
        is_annotation_type,
        is_enum,
        is_record,
        is_value,
        is_sealed,
        permitted_types: permitted_types.into(),
        methods: methods.into(),
        fields: fields.into(),
        has_default_constructor: !is_interface && constructors.is_empty(),
        constructors: constructors.into(),
        record_components: record_components.into(),
    })
}

/// `deriveImplicitPermittedTypes`: classes of the same compilation unit whose direct supertypes
/// include this class.
fn implicit_permitted_types(
    s: &JavaModelSession,
    r: &SourceClassRef,
) -> Result<Vec<JavaClassifierType>> {
    let mut candidates = Vec::new();
    for (i, t) in r.file.unit.types.iter().enumerate() {
        let top = SourceClassRef {
            file: r.file.clone(),
            path: vec![i as u32],
            id: ClassId::new(r.file.package, FqName::ROOT.child(t.name.name), false),
        };
        collect_classes(top, &mut candidates);
    }
    let mut out = Vec::new();
    for c in candidates {
        if c.id == r.id {
            continue;
        }
        let Some(sts) = s.supertypes(c.id)? else {
            continue;
        };
        if sts
            .iter()
            .any(|st| st.classifier == JavaClassifier::Class(r.id))
        {
            out.push(JavaClassifierType::new(JavaClassifier::Class(c.id)));
        }
    }
    Ok(out)
}

fn collect_classes(r: SourceClassRef, out: &mut Vec<SourceClassRef>) {
    let nested: Vec<(usize, Name)> = r
        .decl()
        .members
        .iter()
        .enumerate()
        .filter_map(|(i, m)| match m {
            Member::Type(t) => Some((i, t.name.name)),
            _ => None,
        })
        .collect();
    out.push(r.clone());
    for (i, n) in nested {
        collect_classes(r.nested(i, n), out);
    }
}
