//! JVM declaration headers. Bodies are deliberately replaced by throwing stubs.
#[path = "headers_annotations.rs"]
mod annotation_support;
#[path = "headers_bridges.rs"]
mod bridges;
#[path = "headers_enum_entries.rs"]
mod enum_entries;
#[path = "headers_plugin_deps.rs"]
mod plugin_deps;
#[path = "headers_generated.rs"]
mod generated;
#[path = "headers_inline.rs"]
mod inline_classes;
#[path = "headers_signature.rs"]
mod signature;
#[path = "headers_value.rs"]
mod value_classes;
use crate::{
    body::BodyPhase,
    driver::Analysis,
    source_provider::{DeclSymbol, FileSymbols},
};
use ktrs_jvm::classfile::writer::{ClassWriter, FieldWriter, MethodWriter};
use ktrs_jvm::classfile::Constant;
use ktrs_jvm::classfile::{access as a, InnerClass};
use ktrs_jvm::classfile::{Annotation, Annotations, ElementValue};
use ktrs_jvm::metadata::intern_order::{self, Slot};
use signature::Mode;
use ktrs_jvm::metadata::{flags as mf, proto as p};
use ktrs_sema::hir::{ClassKind, DeclId, DeclKind, HirFile, Modality, Visibility};
use ktrs_sema::name::ClassId;
use ktrs_sema::symbols::{
    status_flags as sf, CallableKind, CallableSymbol, ClassLikeKind, ClassSymbol, ConstValue,
    SessionId, Status, ValueParam,
};
use ktrs_sema::types::{Projection, TypeId, TypeKind, TypeParamId};
use std::borrow::Cow;

/// Returns classpath-relative names and class bytes, in stable name order.
pub fn emit(
    analysis: &Analysis,
    phase: &'static BodyPhase,
    session: SessionId,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let state = &analysis.sessions[session.0 as usize];
    let mut out = Vec::new();
    let mut multifile: std::collections::BTreeMap<String, (ClassWriter, Vec<String>)> =
        std::collections::BTreeMap::new();
    // Classes some source class extends: header mode keeps private ones that are part of a
    // (public) type hierarchy.
    let mut supertypes = std::collections::HashSet::new();
    for symbols in state.sources.file_symbols.iter() {
        for symbol in symbols.decl_symbols.iter().flatten() {
            if let DeclSymbol::Class(c) = symbol {
                for t in c.data().supertypes.get().map(|s| s.as_ref()).unwrap_or(&[]) {
                    if let Some(id) = t.class_id() {
                        supertypes.insert(id);
                    }
                }
            }
        }
    }
    for (index, file) in state.sources.files.iter().enumerate() {
        let source = analysis
            .files
            .iter()
            .find(|f| f.id == file.id)
            .ok_or("source file missing")?;
        let symbols = &state.sources.file_symbols[index];
        let e = Emitter {
            phase,
            tree: &source.tree,
            session,
            file,
            symbols,
            path: &source.path,
            supertypes: &supertypes,
            source_name: source
                .path
                .file_name()
                .ok_or("source filename missing")?
                .to_string_lossy()
                .into_owned(),
            java_parameters: state.session.compilation.java_parameters,
            module: state
                .session
                .compilation
                .module_name
                .as_deref()
                .unwrap_or("main"),
        };
        // Top-level callables and typealiases, in declaration order (metadata interning order).
        let mut top = Vec::new();
        for &d in &file.declarations {
            match symbols.get(d) {
                Some(DeclSymbol::Class(c)) if c.data().like != ClassLikeKind::TypeAlias => {
                    {
                        let hoisted = e.class(c, d, &mut out)?;
                        if !hoisted.is_empty() {
                            return Err("top-level class has companion-only fields".into());
                        }
                    }
                }
                Some(symbol @ (DeclSymbol::Callable(_) | DeclSymbol::Class(_))) => top.push(symbol),
                _ => {}
            }
        }
        // Header mode emits no facade for a file whose top-level declarations are all private
        // callables.
        let visible = top.iter().any(|symbol| match symbol {
            DeclSymbol::Callable(c) => !c
                .data()
                .status
                .get()
                .is_some_and(|s| matches!(s.visibility, Visibility::Private | Visibility::PrivateToThis)),
            _ => true,
        });
        if visible {
            let stem = source
                .path
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or("non UTF-8 Kotlin filename")?;
            let mut chars = stem.chars();
            let first = chars
                .next()
                .ok_or("empty Kotlin filename")?
                .to_uppercase()
                .to_string();
            let facade = file_annotation_string(file, "JvmName")?
                .unwrap_or_else(|| format!("{}{}Kt", first, chars.as_str()));
            let is_multifile = file_has_annotation(file, "JvmMultifileClass");
            let name = if file.package.is_root() {
                facade
            } else {
                format!("{}/{}", file.package.as_slash_str(), facade)
            };
            let facade_name = name.clone();
            let name = if is_multifile {
                format!("{name}__{}{}Kt", first, chars.as_str())
            } else {
                name
            };
            let mut writer = ClassWriter::new(name);
            writer.access_flags |= a::FINAL;
            writer.source_file = source
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned());
            let mut meta = Meta::new(e.phase.r, e.session);
            let mut package = p::Package::default();
            for symbol in top {
                match symbol {
                    DeclSymbol::Callable(c) => e.callable(
                        &mut writer,
                        &mut meta,
                        &mut package.function,
                        &mut package.property,
                        c,
                        true,
                        false,
                    )?,
                    DeclSymbol::Class(alias) => {
                        package.type_alias.push(meta.alias(alias)?);
                        meta.order.push(Slot::TypeAlias(package.type_alias.len() - 1));
                    }
                    _ => unreachable!("filtered above"),
                }
            }
            if e.module != "main" {
                package.jvm_package_module_name = Some(meta.string(e.module));
            }
            if is_multifile {
                let entry = multifile.entry(facade_name.clone()).or_insert_with(|| {
                    let mut w = ClassWriter::new(&facade_name);
                    w.access_flags |= a::FINAL;
                    (w, Vec::new())
                });
                entry.1.push(writer.name.clone());
                entry.0.methods.extend(
                    writer
                        .methods
                        .iter()
                        .filter(|m| m.access_flags & a::PRIVATE == 0)
                        .cloned(),
                );
                // Const/@JvmField fields live on the facade; backing fields stay in the part.
                let (public, private): (Vec<_>, Vec<_>) = std::mem::take(&mut writer.fields)
                    .into_iter()
                    .partition(|f| f.access_flags & a::PRIVATE == 0);
                entry.0.fields.extend(public);
                writer.fields = private;
                writer.access_flags = a::FINAL | a::SUPER | a::SYNTHETIC;
                e.finish(
                    &mut writer,
                    &mut meta,
                    Metadata::MultifilePackage(package, facade_name),
                    &mut out,
                )?;
            } else {
                let mut values = Vec::new();
                for &annotation in &file.file_annotations {
                    values.push(
                        crate::phases::annotations::header_file_annotation_value(phase.r, source.id, annotation)
                            .ok_or("file annotation arguments are unresolved")?,
                    );
                }
                writer.annotations = e.annotations(&values)?;
                e.finish(&mut writer, &mut meta, Metadata::Package(package), &mut out)?;
            }
        }
    }
    for (_, (mut writer, mut parts)) in multifile {
        parts.sort();
        writer.annotations.visible.push(Annotation {
            type_descriptor: "Lkotlin/Metadata;".into(),
            elements: vec![
                (
                    "mv".into(),
                    ElementValue::Array(vec![
                        ElementValue::Int(2),
                        ElementValue::Int(4),
                        ElementValue::Int(0),
                    ]),
                ),
                ("k".into(), ElementValue::Int(4)),
                ("xi".into(), ElementValue::Int(48)),
                (
                    "d1".into(),
                    ElementValue::Array(
                        parts
                            .into_iter()
                            .map(|s| ElementValue::String(s.into()))
                            .collect(),
                    ),
                ),
            ],
        });
        out.push((
            format!("{}.class", writer.name),
            writer.write().map_err(|e| e.to_string())?,
        ));
    }
    let target = state
        .session
        .compilation
        .jvm_target
        .as_deref()
        .unwrap_or("1.8");
    // Gradle's JvmTarget names (`JVM_1_8`, `JVM_25`) as well as kotlinc's (`1.8`, `25`).
    let target = target.strip_prefix("JVM_").unwrap_or(target);
    let target = target
        .strip_prefix("1_")
        .or_else(|| target.strip_prefix("1."))
        .unwrap_or(target)
        .parse::<u16>()
        .map_err(|_| format!("invalid JVM target: {target}"))?;
    if !(8..=25).contains(&target) {
        return Err(format!("unsupported JVM target {target}"));
    }
    for (_, bytes) in &mut out {
        bytes[6..8].copy_from_slice(&(target + 44).to_be_bytes());
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    if out.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err("multiple source files emit the same JVM class".into());
    }
    Ok(out)
}
struct Emitter<'a> {
    phase: &'static BodyPhase,
    tree: &'a ktrs_syntax::SyntaxTree,
    session: SessionId,
    file: &'a HirFile,
    symbols: &'a FileSymbols,
    module: &'a str,
    source_name: String,
    path: &'a std::path::Path,
    supertypes: &'a std::collections::HashSet<ClassId>,
    java_parameters: bool,
}
enum Metadata {
    Class(p::Class),
    Package(p::Package),
    MultifilePackage(p::Package, String),
}
impl Emitter<'_> {
    fn class(&self, c: ClassSymbol, d: DeclId, out: &mut Vec<(String, Vec<u8>)>) -> Result<Vec<FieldWriter>, String> {
        self.class_inner(c, d, out).map_err(|e| self.locate(e, c.data().origin, c.class_id().short_name().as_str()))
    }
    /// Prefixes an emission error with `path:line: name` of the declaration it concerns (once;
    /// errors from members are already located).
    fn locate(&self, error: String, origin: ktrs_sema::symbols::Origin, name: &str) -> String {
        let path = self.path.display().to_string();
        if error.starts_with(&path) {
            return error;
        }
        let line = match origin {
            ktrs_sema::symbols::Origin::Source { file, decl, .. } => {
                let source = self.phase.r.hir_file(file).decl(decl).source.node;
                if source.is_none() || !std::ptr::eq(&**self.phase.r.hir_file(file), self.file) {
                    None
                } else {
                    let start = self.tree.node(ktrs_syntax::NodeId(source.0)).start as usize;
                    Some(self.tree.text()[..start.min(self.tree.text().len())].matches('\n').count() + 1)
                }
            }
            _ => None,
        };
        match line {
            Some(line) => format!("{path}:{line}: {name}: {error}"),
            None => format!("{path}: {name}: {error}"),
        }
    }
    fn class_inner(
        &self,
        c: ClassSymbol,
        d: DeclId,
        out: &mut Vec<(String, Vec<u8>)>,
    ) -> Result<Vec<FieldWriter>, String> {
        let data = c.data();
        let status = *data.status.get().ok_or("class status not resolved")?;
        let kind = match data.like {
            ClassLikeKind::Class(k) => k,
            _ => return Err("unsupported class-like declaration".into()),
        };
        let mut writer = ClassWriter::new(internal(c.class_id()));
        writer.source_file = Some(self.source_name.clone());
        // Class files know only public and package-private; InnerClasses keeps the rest.
        writer.access_flags = match status.visibility {
            Visibility::Private | Visibility::PrivateToThis => 0,
            _ => a::PUBLIC,
        } | a::SUPER;
        if status.modality == Modality::Final {
            writer.access_flags |= a::FINAL;
        }
        if matches!(status.modality, Modality::Abstract | Modality::Sealed) {
            writer.access_flags |= a::ABSTRACT;
        }
        if kind == ClassKind::Interface {
            writer.access_flags =
                (writer.access_flags & !(a::FINAL | a::SUPER)) | a::INTERFACE | a::ABSTRACT;
        }
        if kind == ClassKind::AnnotationClass {
            writer.access_flags = (writer.access_flags & !(a::FINAL | a::SUPER))
                | a::INTERFACE
                | a::ABSTRACT
                | a::ANNOTATION;
        }
        if kind == ClassKind::EnumClass {
            writer.access_flags = (writer.access_flags & !(a::FINAL | a::ABSTRACT)) | a::ENUM | self.enum_modality_flags(c);
        }
        let mut meta = Meta::new(self.phase.r, self.session);
        // Inner classes see their outers' type parameters too; only their own are declared.
        // A nested class's serializer continues its outers' type-parameter ids.
        let mut outer = c.class_id().outer();
        let mut chain = Vec::new();
        while let Some(id) = outer {
            if let Some(o) = self.phase.r.class_like(self.session, id) {
                chain.push(o);
            }
            outer = id.outer();
        }
        for o in chain.iter().rev() {
            let own: Vec<TypeParamId> = o
                .data()
                .type_parameters
                .iter()
                .copied()
                .filter(|t| t.data().owner.get() == Some(&ktrs_sema::symbols::TypeParamOwner::Class(*o)))
                .collect();
            meta.register(&own);
        }
        meta.register(&data.type_parameters);
        let own_params: Vec<TypeParamId> = data
            .type_parameters
            .iter()
            .copied()
            .filter(|t| t.data().owner.get() == Some(&ktrs_sema::symbols::TypeParamOwner::Class(c)))
            .collect();
        let class_annotations =
            self.meta_annotations(&mut meta, data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]))?;
        let mut cp = p::Class {
            fq_name: meta.writer.class_name(c.class_id().as_string()),
            flags: nondefault(class_flags(status, kind) | i32::from(!class_annotations.is_empty()), 6),
            annotation: class_annotations,
            type_parameter: Vec::new(),
            ..Default::default()
        };
        // The class serializer's own declaration: its type parameters are referenced by name
        // in their bounds and in supertypes.
        meta.by_name = own_params.clone();
        cp.type_parameter = meta.parameters(&own_params)?;

        for &ty in data
            .supertypes
            .get()
            .ok_or("supertypes not resolved")?
            .iter()
        {
            cp.supertype.push(meta.ty(ty)?);
            let class = match ty.kind() {
                TypeKind::Class { class, .. } => *class,
                _ => return Err("non class supertype".into()),
            };
            let is_interface = self
                .phase
                .r
                .class_like(self.session, class)
                .is_some_and(|s| {
                    matches!(
                        s.data().like,
                        ClassLikeKind::Class(ClassKind::Interface | ClassKind::AnnotationClass)
                    )
                });
            if is_interface {
                writer.interfaces.push(mapped(class));
            } else {
                writer.super_name = Some(mapped(class));
            }
        }
        meta.by_name.clear();
        let companion_dropped = data.companion.is_some_and(|name| {
            self.phase.r.class_like(self.session, c.class_id().nested(name)).is_some_and(|k| {
                self.effectively_private(k) && !self.supertypes.contains(&k.class_id())
            })
        });
        // A companion the serialization plugin generated is emitted like a declared one.
        let generated_companion = if data.companion.is_none() { self.generated_companion(c) } else { None };
        let companion_name = data.companion.or(generated_companion.map(|k| k.class_id().short_name()));
        if let Some(name) = companion_name {
            cp.companion_object_name = Some(meta.string(name.as_str()));
        }
        if let Some(companion) = generated_companion {
            cp.nested_class_name.push(meta.string(companion.class_id().short_name().as_str()));
            meta.late.push((
                Slot::NestedClass(cp.nested_class_name.len() - 1),
                MemberKey { priority: 2, name: companion.class_id().short_name().as_str().to_string(), receiver: false, value_parameters: 0, type_parameters: 0 },
            ));
            let inner = self.generated_companion_class(c, companion, out)?;
            writer.inner_classes.push(inner);
        }
        if let Some(name) = companion_name.filter(|_| !companion_dropped) {
            let mut field = FieldWriter::new(
                name.as_str(),
                format!("L{};", internal(c.class_id().nested(name))),
                a::PUBLIC | a::STATIC | a::FINAL,
            );
            field.annotations.invisible.push(not_null());
            writer.fields.push(field);
        }
        if kind == ClassKind::Object && !status.has(sf::COMPANION) {
            let mut field = FieldWriter::new("INSTANCE", format!("L{};", writer.name), a::PUBLIC | a::STATIC | a::FINAL);
            field.annotations.invisible.push(not_null());
            writer.fields.push(field);
        }
        if status.has(sf::COMPANION) {
            if self.outer_is_interface(c) {
                writer.fields.push(FieldWriter::new(
                    "$$INSTANCE",
                    format!("L{};", writer.name),
                    a::STATIC | a::FINAL | a::SYNTHETIC,
                ));
            } else {
                writer.methods.push(MethodWriter::new(
                    "<init>",
                    "(Lkotlin/jvm/internal/DefaultConstructorMarker;)V",
                    a::PUBLIC | a::SYNTHETIC,
                ));
            }
        }
        if status.has(sf::INNER) {
            let outer = c.class_id().outer().ok_or("inner outer missing")?;
            let mut field = FieldWriter::new(
                "this$0",
                format!("L{};", internal(outer)),
                a::FINAL | a::SYNTHETIC,
            );
            let outer_params: Vec<Projection> = data
                .type_parameters
                .iter()
                .filter(|t| !own_params.contains(t))
                .map(|&t| Projection::Invariant(TypeId::type_parameter(t, false)))
                .collect();
            if !outer_params.is_empty() {
                field.signature = Some(self.type_signature(TypeId::class(outer, outer_params, false), Mode::Return)?);
            }
            writer.fields.push(field);
        }
        if let Some(outer) = c.class_id().outer() {
            writer.inner_classes.push(InnerClass {
                inner_class: writer.name.clone().into(),
                outer_class: Some(internal(outer).into()),
                inner_name: Some(c.class_id().short_name().as_str().to_string().into()),
                access_flags: self.inner_class_flags(c),
            });
        }
        if let DeclKind::Class(cd) = &self.file.decl(d).kind {
            for &member in &cd.declarations {
                if kind == ClassKind::EnumClass
                    && matches!(
                        self.file.decl(member).source.kind,
                        ktrs_sema::hir::SrcKind::Desugared(
                            ktrs_sema::hir::Desugaring::EnumValuesFunction
                                | ktrs_sema::hir::Desugaring::EnumValueOfFunction
                                | ktrs_sema::hir::Desugaring::EnumEntriesProperty
                        )
                    )
                {
                    continue;
                }
                match self.symbols.get(member) {
                    Some(DeclSymbol::Class(nested))
                        if nested.data().like == ClassLikeKind::TypeAlias =>
                    {
                        cp.type_alias.push(meta.alias(nested)?);
                        meta.order.push(Slot::TypeAlias(cp.type_alias.len() - 1));
                    }
                    Some(DeclSymbol::Class(nested)) => {
                        cp.nested_class_name
                            .push(meta.string(nested.class_id().short_name().as_str()));
                        let slot = Slot::NestedClass(cp.nested_class_name.len() - 1);
                        let private = nested.data().status.get().is_some_and(|s| {
                            matches!(s.visibility, Visibility::Private | Visibility::PrivateToThis)
                        });
                        if private && !self.extends_sealed(nested) && !self.supertypes.contains(&nested.class_id()) {
                            let name = nested.class_id().short_name().as_str().to_string();
                            meta.late.push((slot, MemberKey { priority: 2, name, receiver: false, value_parameters: 0, type_parameters: 0 }));
                        } else {
                            meta.order.push(slot);
                        }
                        // Header mode drops (effectively) private nested classes, except those
                        // in a type hierarchy: sealed inheritors and supertypes of other classes.
                        if self.effectively_private(nested)
                            && !self.extends_sealed(nested)
                            && !self.supertypes.contains(&nested.class_id())
                        {
                            continue;
                        }
                        writer.inner_classes.push(InnerClass {
                            inner_class: internal(nested.class_id()).into(),
                            outer_class: Some(writer.name.clone().into()),
                            inner_name: Some(
                                nested.class_id().short_name().as_str().to_string().into(),
                            ),
                            access_flags: self.inner_class_flags(nested),
                        });
                        // Companion property fields live on the outer class.
                        for mut field in self.class(nested, member, out)? {
                            field.access_flags |= a::STATIC;
                            // The companion's accessors reach private outer fields through
                            // `access$get<Name>$cp` / `access$set<Name>$cp`.
                            if field.access_flags & a::PRIVATE != 0 && field.constant_value.is_none() {
                                let getter = if field.name.starts_with("is")
                                    && field.name.as_bytes().get(2).is_some_and(|c| c.is_ascii_uppercase())
                                {
                                    field.name.clone()
                                } else {
                                    format!("get{}", capitalize(&field.name))
                                };
                                let mut get = MethodWriter::new(
                                    format!("access${getter}$cp"),
                                    format!("(){}", field.descriptor),
                                    a::PUBLIC | a::STATIC | a::FINAL | a::SYNTHETIC,
                                );
                                get.signature = field.signature.as_ref().map(|s| format!("(){s}"));
                                writer.methods.push(get);
                                if field.access_flags & a::FINAL == 0 {
                                    let mut set = MethodWriter::new(
                                        format!("access$set{}$cp", capitalize(&field.name)),
                                        format!("({})V", field.descriptor),
                                        a::PUBLIC | a::STATIC | a::FINAL | a::SYNTHETIC,
                                    );
                                    set.signature = field.signature.as_ref().map(|s| format!("({s})V"));
                                    writer.methods.push(set);
                                }
                            }
                            writer.fields.push(field);
                        }
                        if nested
                            .data()
                            .status
                            .get()
                            .is_some_and(|s| s.has(sf::COMPANION))
                        {
                            if let Some(members) = nested.data().members.get() {
                                for call in members.callables.values().flatten() {
                                    if call.kind() == CallableKind::Function
                                        && call.data().annotations.get().is_some_and(|a| {
                                            has_annotation(a, "kotlin/jvm/JvmStatic")
                                        })
                                    {
                                        let (bridge, _) = self.method(*call, true, false)?;
                                        writer.methods.push(bridge);
                                    } else if call.kind() == CallableKind::Property
                                        && call.data().annotations.get().is_some_and(|a| {
                                            has_annotation(a, "kotlin/jvm/JvmStatic")
                                        })
                                    {
                                        // Static copies of a @JvmStatic companion property's accessors.
                                        let mut scratch = ClassWriter::new(writer.name.clone());
                                        let (mut functions, mut properties) = (Vec::new(), Vec::new());
                                        self.callable(&mut scratch, &mut Meta::default(), &mut functions, &mut properties, *call, true, false)?;
                                        writer.methods.extend(scratch.methods.into_iter().filter(|m| m.access_flags & a::SYNTHETIC == 0));
                                    }
                                }
                            }
                        }
                    }
                    Some(DeclSymbol::Callable(call))
                        if call.kind() == CallableKind::Constructor =>
                    {
                        let (mut m, params) = self.method(call, false, false)?;
                        if kind == ClassKind::EnumClass {
                            let old = m.descriptor.clone();
                            m.descriptor = format!("(Ljava/lang/String;I{}", &old[1..]);
                            m.signature = Some(old);
                        }
                        let secondary = matches!(&self.file.decl(member).kind,DeclKind::Constructor(c) if !c.is_primary);
                        let dropped = secondary
                            && call.data().status.get().is_some_and(|s| {
                                matches!(s.visibility, Visibility::Private | Visibility::PrivateToThis)
                            });
                        let mut flags = common(
                            *call
                                .data()
                                .status
                                .get()
                                .ok_or("constructor status missing")?,
                            false,
                        ) & 15;
                        if secondary {
                            flags |= mf::IS_SECONDARY.to_flags(1);
                        }
                        let annotations = self.declared_meta_annotations(&mut meta, call)?;
                        flags |= i32::from(!annotations.is_empty());
                        let mut value_parameter = self.values(&mut meta, &params)?;
                        if kind == ClassKind::AnnotationClass {
                            for (proto, param) in value_parameter.iter_mut().zip(&params) {
                                let Some(symbol) = param.symbol else { continue };
                                if let Some(default) = annotation_support::annotation_default(self.phase, symbol)? {
                                    proto.annotation_parameter_default_value = Some(meta.annotation_value(&default)?);
                                }
                            }
                        }
                        cp.constructor.push(p::Constructor {
                            flags: nondefault(flags, 6),
                            value_parameter,
                            // Annotation classes have no JVM constructor; header mode drops
                            // private secondary constructors.
                            // A constructor hidden behind its DefaultConstructorMarker overload
                            // because of inline-class parameters is called through that one.
                            jvm_constructor_signature: (kind != ClassKind::AnnotationClass && !dropped).then(|| {
                                if self.constructor_hidden_by_inline_classes(call) {
                                    let marker = format!("{}Lkotlin/jvm/internal/DefaultConstructorMarker;)V", &m.descriptor[..m.descriptor.len() - 2]);
                                    meta.method_sig(&m.name, &marker)
                                } else {
                                    meta.method_sig(&m.name, &m.descriptor)
                                }
                            }),
                            annotation: annotations,
                            ..Default::default()
                        });
                        if kind != ClassKind::AnnotationClass && !dropped {
                            self.defaults(&mut writer, call, &m, false)?;
                            if status.modality == Modality::Sealed || self.constructor_hidden_by_inline_classes(call) {
                                // Sealed constructors and constructors taking inline classes are
                                // private on the JVM; callers use a synthetic public overload
                                // taking a DefaultConstructorMarker.
                                m.access_flags = (m.access_flags & !(a::PUBLIC | a::PROTECTED)) | a::PRIVATE;
                                let marker = format!(
                                    "{}Lkotlin/jvm/internal/DefaultConstructorMarker;)V",
                                    &m.descriptor[..m.descriptor.len() - 2]
                                );
                                writer.methods.push(MethodWriter::new("<init>", marker, a::PUBLIC | a::SYNTHETIC));
                            }
                            writer.methods.push(m);
                        }
                    }
                    Some(DeclSymbol::Callable(call)) if call.kind() == CallableKind::EnumEntry => {
                        let n = call.name().as_str();
                        writer.fields.push(FieldWriter::new(
                            n,
                            format!("L{};", writer.name),
                            a::PUBLIC | a::STATIC | a::FINAL | a::ENUM,
                        ));
                        let annotation = self.declared_meta_annotations(&mut meta, call)?;
                        cp.enum_entry.push(p::EnumEntry {
                            name: Some(meta.string(n)),
                            annotation,
                            ..Default::default()
                        });
                        meta.order.push(Slot::EnumEntry(cp.enum_entry.len() - 1));
                        if let Some(inner) = self.enum_entry_class(c, call, out)? {
                            writer.inner_classes.push(inner);
                        }
                    }
                    Some(DeclSymbol::Callable(call)) => self.callable(
                        &mut writer,
                        &mut meta,
                        &mut cp.function,
                        &mut cp.property,
                        call,
                        false,
                        kind == ClassKind::Interface || kind == ClassKind::AnnotationClass,
                    )?,
                    _ => {}
                }
            }
        }
        // An instance field sharing its name with a hoisted companion field is `name$1`.
        let statics: Vec<String> =
            writer.fields.iter().filter(|f| f.access_flags & a::STATIC != 0).map(|f| f.name.clone()).collect();
        for field in writer.fields.iter_mut().filter(|f| f.access_flags & a::STATIC == 0 && statics.contains(&f.name)) {
            let property_name = meta.string(&field.name);
            field.name = format!("{}$1", field.name);
            let renamed = meta.string(&field.name);
            for prop in cp.property.iter_mut().filter(|p| p.name == property_name) {
                if let Some(f) = prop.jvm_property_signature.as_mut().and_then(|ps| ps.field.as_mut()) {
                    f.name = Some(renamed);
                }
            }
        }
        // kotlinx-serialization's `serializer()` factories of a declared companion or object.
        self.emit_serializer_factories(c, &mut writer, &mut cp, &mut meta)?;
        if self.needs_no_arg_constructor(c, kind, status) {
            no_arg_constructor(&mut writer, &mut cp, &mut meta)?;
        }
        if status.modality == Modality::Sealed {
            // SealedClassInheritors.kt stores inheritors sorted by fully qualified name.
            let mut inheritors: Vec<ClassId> =
                data.sealed_inheritors.get().map(|i| i.to_vec()).unwrap_or_default();
            inheritors.sort_by_key(|id| id.as_string().replace('/', "."));
            for id in inheritors {
                cp.sealed_subclass_fq_name.push(meta.writer.class_name(id.as_string()));
            }
        }
        if kind == ClassKind::EnumClass {
            cp.flags = Some(cp.flags.unwrap_or(6) | mf::HAS_ENUM_ENTRIES.to_flags(1));
            let array = format!("[L{};", writer.name);
            writer.fields.push(FieldWriter::new(
                "$VALUES",
                &array,
                a::PRIVATE | a::STATIC | a::FINAL | a::SYNTHETIC,
            ));
            writer.fields.push(FieldWriter::new(
                "$ENTRIES",
                "Lkotlin/enums/EnumEntries;",
                a::PRIVATE | a::STATIC | a::FINAL | a::SYNTHETIC,
            ));
            // Unlike full compilation, -Xheader-mode emits values/valueOf without nullability
            // annotations (getEntries keeps @NotNull).
            writer.methods.push(MethodWriter::new(
                "values",
                format!("(){array}"),
                a::PUBLIC | a::STATIC,
            ));
            writer.methods.push(MethodWriter::new(
                "valueOf",
                format!("(Ljava/lang/String;)L{};", writer.name),
                a::PUBLIC | a::STATIC,
            ));
            let mut entries = MethodWriter::new(
                "getEntries",
                "()Lkotlin/enums/EnumEntries;",
                a::PUBLIC | a::STATIC,
            );
            entries.signature = Some(format!("()Lkotlin/enums/EnumEntries<L{};>;", writer.name));
            entries.annotations.invisible.push(Annotation {
                type_descriptor: "Lorg/jetbrains/annotations/NotNull;".into(),
                elements: Vec::new(),
            });
            writer.methods.push(entries);
            writer.methods.push(MethodWriter::new(
                "$values",
                format!("(){array}"),
                a::PRIVATE | a::STATIC | a::FINAL | a::SYNTHETIC,
            ));
        }
        if status.has(sf::VALUE_CLASS) {
            value_classes::lower(self, c, d, &mut writer, &mut cp, &mut meta)?;
        }
        if status.has(sf::DATA) {
            for (name, desc, ret, params) in [
                ("equals", "(Ljava/lang/Object;)Z", "kotlin/Boolean", true),
                ("hashCode", "()I", "kotlin/Int", false),
                ("toString", "()Ljava/lang/String;", "kotlin/String", false),
            ] {
                if writer.methods.iter().any(|m| m.name == name) || self.final_in_superclass(c, name, usize::from(params)) {
                    continue;
                }
                let mut method = MethodWriter::new(name, desc, a::PUBLIC);
                if name == "toString" {
                    method.annotations.invisible.push(Annotation {
                        type_descriptor: "Lorg/jetbrains/annotations/NotNull;".into(),
                        elements: Vec::new(),
                    });
                }
                if params {
                    method
                        .invisible_parameter_annotations
                        .push(vec![Annotation {
                            type_descriptor: "Lorg/jetbrains/annotations/Nullable;".into(),
                            elements: Vec::new(),
                        }]);
                }
                writer.methods.push(method);
                let return_type = TypeId::class(
                    ClassId::from_string(ret),
                    ktrs_sema::types::Args::new(),
                    false,
                );
                let n = meta.string(name);
                let r = meta.ty(return_type)?;
                let values = if params {
                    meta.values(&[ValueParam {
                        name: ktrs_sema::name::Name::new("other"),
                        ty: TypeId::class(
                            ClassId::from_string("kotlin/Any"),
                            ktrs_sema::types::Args::new(),
                            true,
                        ),
                        vararg_element: None,
                        has_default: false,
                        is_crossinline: false,
                        is_noinline: false,
                        symbol: None,
                    }])?
                } else {
                    Vec::new()
                };
                let flags =
                    214 | if name == "equals" {
                        mf::IS_OPERATOR.to_flags(1)
                    } else {
                        0
                    } | mf::RETURN_VALUE_STATUS_FUNCTION.to_flags(1);
                cp.function.push(p::Function {
                    name: n,
                    flags: Some(flags),
                    return_type: Some(r),
                    value_parameter: values,
                    ..Default::default()
                });
                // Fake overrides of Any members: not declared, so sorted after declared ones.
                meta.late.push((Slot::Function(cp.function.len() - 1), MemberKey::function(name, false, usize::from(params), 0)));
            }
        }
        bridges::emit(self, c, d, &mut writer)?;
        // Default methods inherited from superinterfaces (compiled with DefaultImpls).
        let inherited = bridges::inherited_defaults(self, c)?;
        if kind != ClassKind::Interface {
            for method in inherited.iter() {
                if !writer.methods.iter().any(|m| m.name == method.name && m.descriptor == method.descriptor) {
                    // kotlinc marks these DefaultImpls-delegating copies ACC_BRIDGE.
                    let mut method = method.clone();
                    method.access_flags |= a::BRIDGE;
                    writer.methods.push(method);
                }
            }
        }
        if kind == ClassKind::Interface {
            cp.jvm_class_flags = Some(3);
            let mut defaults: Vec<_> = writer
                .methods
                .iter()
                .filter(|m| m.access_flags & (a::ABSTRACT | a::STATIC) == 0)
                .cloned()
                .collect();
            defaults.extend(inherited);
            let default_stubs: Vec<_> = writer
                .methods
                .iter()
                .filter(|m| m.access_flags & a::STATIC != 0 && m.name.ends_with("$default"))
                .cloned()
                .collect();
            let interface_params = self.type_parameters_signature(&own_params)?;
            let this_signature = if own_params.is_empty() {
                format!("L{};", writer.name)
            } else {
                let args: Vec<Projection> =
                    own_params.iter().map(|&t| Projection::Invariant(TypeId::type_parameter(t, false))).collect();
                self.type_signature(TypeId::class(c.class_id(), args, false), Mode::Parameter)?
            };
            if !defaults.is_empty() || !default_stubs.is_empty() {
                let mut impls = ClassWriter::new(format!("{}$DefaultImpls", writer.name));
                impls.access_flags |= a::FINAL;
                impls.source_file = writer.source_file.clone();
                let inner = InnerClass {
                    inner_class: impls.name.clone().into(),
                    outer_class: Some(writer.name.clone().into()),
                    inner_name: Some("DefaultImpls".into()),
                    access_flags: a::PUBLIC | a::STATIC | a::FINAL,
                };
                writer.inner_classes.push(inner.clone());
                impls.inner_classes.push(inner);
                for method in defaults {
                    let desc = format!("(L{};{}", writer.name, &method.descriptor[1..]);
                    let mut bridge = MethodWriter::new(
                        format!("access${}$jd", method.name),
                        &desc,
                        a::PUBLIC | a::STATIC | a::SYNTHETIC,
                    );
                    bridge.signature = None;
                    writer.methods.push(bridge);
                    let mut method = method;
                    // The static copy declares the interface's type parameters before its own
                    // and takes the interface instance first.
                    if method.signature.is_some() || !own_params.is_empty() {
                        let own = method.signature.clone().unwrap_or_else(|| method.descriptor.clone());
                        let (own_params_sig, rest) = match own.strip_prefix('<') {
                            Some(_) => {
                                let end = generic_params_end(&own).ok_or("malformed method signature")?;
                                (own[1..end - 1].to_string(), own[end..].to_string())
                            }
                            None => (String::new(), own),
                        };
                        let iface = interface_params.strip_prefix('<').and_then(|p| p.strip_suffix('>')).unwrap_or("");
                        let params = format!("{iface}{own_params_sig}");
                        let params = if params.is_empty() { String::new() } else { format!("<{params}>") };
                        method.signature = Some(format!("{params}({this_signature}{}", &rest[1..]));
                    }
                    method.descriptor = desc;
                    method.access_flags = a::PUBLIC | a::STATIC;
                    method.deprecated = true;
                    method.annotations.visible.push(Annotation {
                        type_descriptor: "Ljava/lang/Deprecated;".into(),
                        elements: Vec::new(),
                    });
                    method.invisible_parameter_annotations.insert(
                        0,
                        vec![Annotation {
                            type_descriptor: "Lorg/jetbrains/annotations/NotNull;".into(),
                            elements: Vec::new(),
                        }],
                    );
                    impls.methods.push(method);
                }
                impls.methods.extend(default_stubs);
                impls.annotations.visible.push(Annotation {
                    type_descriptor: "Lkotlin/Metadata;".into(),
                    elements: vec![
                        (
                            "mv".into(),
                            ElementValue::Array(vec![
                                ElementValue::Int(2),
                                ElementValue::Int(4),
                                ElementValue::Int(0),
                            ]),
                        ),
                        ("k".into(), ElementValue::Int(3)),
                        ("xi".into(), ElementValue::Int(816)),
                    ],
                });
                out.push((
                    format!("{}.class", impls.name),
                    impls.write().map_err(|e| e.to_string())?,
                ));
            }
        }
        // Kotlin collection supertypes add the JVM marker interfaces (read-only: KMappedMarker).
        let mut markers: Vec<String> = Vec::new();
        for t in data.supertypes.get().map(|s| s.as_ref()).unwrap_or(&[]) {
            let Some(id) = t.class_id() else { continue };
            let marker = match id.as_string().as_str() {
                "kotlin/collections/Iterable" | "kotlin/collections/Collection" | "kotlin/collections/List"
                | "kotlin/collections/Set" | "kotlin/collections/Map" | "kotlin/collections/Map.Entry"
                | "kotlin/collections/Iterator" | "kotlin/collections/ListIterator" => "KMappedMarker",
                "kotlin/collections/MutableIterable" => "KMutableIterable",
                "kotlin/collections/MutableCollection" => "KMutableCollection",
                "kotlin/collections/MutableList" => "KMutableList",
                "kotlin/collections/MutableSet" => "KMutableSet",
                "kotlin/collections/MutableMap" => "KMutableMap",
                "kotlin/collections/MutableMap.MutableEntry" => "KMutableMap$Entry",
                "kotlin/collections/MutableIterator" => "KMutableIterator",
                "kotlin/collections/MutableListIterator" => "KMutableListIterator",
                _ => continue,
            };
            let marker = format!("kotlin/jvm/internal/markers/{marker}");
            if !markers.contains(&marker) {
                markers.push(marker);
            }
        }
        writer.interfaces.extend(markers.iter().cloned());
        if !own_params.is_empty()
            || data
                .supertypes
                .get()
                .is_some_and(|s| s.iter().any(|t| self.generic(*t)))
        {
            let mut sig = self.type_parameters_signature(&own_params)?;
            let supers = data.supertypes.get().ok_or("supertypes absent")?;
            let mut class_super = None;
            let mut interfaces = Vec::new();
            for &ty in supers.iter() {
                let desc = descriptor(ty, false, false)?;
                if writer.interfaces.iter().any(|i| desc == format!("L{i};")) {
                    interfaces.push(self.type_signature(ty, Mode::Super)?);
                } else {
                    class_super = Some(self.type_signature(ty, Mode::Super)?);
                }
            }
            sig.push_str(class_super.as_deref().unwrap_or("Ljava/lang/Object;"));
            for i in interfaces {
                sig.push_str(&i);
            }
            for marker in &markers {
                sig.push_str(&format!("L{marker};"));
            }
            // A `Nothing` argument (Void) in a supertype makes kotlinc skip the class Signature.
            let nothing = supers.iter().any(|t| matches!(t.kind(), TypeKind::Class { args, .. }
                if args.iter().any(|a| !matches!(a, Projection::In(_)) && a.type_or_none().is_some_and(|x| matches!(x.kind(), TypeKind::Class { class, .. } if class.as_string() == "kotlin/Nothing")))));
            if !nothing {
                writer.signature = Some(sig);
            }
        }
        if self.module != "main" {
            cp.jvm_class_module_name = Some(meta.string(self.module));
        }
        writer.annotations = if kind == ClassKind::AnnotationClass {
            annotation_support::annotation_class_annotations(
                self.phase,
                self.session,
                data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]),
            )?
        } else {
            self.annotations(data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]))?
        };
        // Companion property fields move to the outer class; an interface keeps only its
        // companion's const/@JvmField fields, the rest stay private in the companion.
        let mut hoisted = Vec::new();
        if status.has(sf::COMPANION) {
            let outer_is_interface = self.outer_is_interface(c);
            let fields = std::mem::take(&mut writer.fields);
            let (moved, kept): (Vec<_>, Vec<_>) = if outer_is_interface {
                // Interface companions keep their fields; consts are also copied to the
                // interface, and header mode drops @JvmField fields.
                let kept: Vec<_> = fields
                    .into_iter()
                    .filter(|f| f.name == "$$INSTANCE" || f.access_flags & a::PRIVATE != 0 || f.constant_value.is_some())
                    .collect();
                (kept.iter().filter(|f| f.constant_value.is_some()).cloned().collect(), kept)
            } else {
                fields.into_iter().partition(|f| f.name != "$$INSTANCE")
            };
            hoisted = moved;
            writer.fields = kept
                .into_iter()
                .map(|mut f| {
                    f.access_flags |= a::STATIC;
                    f
                })
                .collect();
        }
        self.finish(&mut writer, &mut meta, Metadata::Class(cp), out)?;
        Ok(hoisted)
    }
    /// InnerClasses lists every nested class the class file mentions (itself, its outers,
    /// members, and classes in descriptors and signatures), with the nested class's flags.
    fn complete_inner_classes(&self, w: &mut ClassWriter) {
        let mut names: Vec<String> = vec![w.name.clone()];
        names.extend(w.super_name.iter().cloned());
        names.extend(w.interfaces.iter().cloned());
        let mut texts: Vec<String> = w.signature.iter().cloned().collect();
        for f in &w.fields {
            texts.push(f.descriptor.clone());
            texts.extend(f.signature.iter().cloned());
        }
        for m in &w.methods {
            texts.push(m.descriptor.clone());
            texts.extend(m.signature.iter().cloned());
            names.extend(m.exceptions.iter().cloned());
        }
        for text in &texts {
            // `L<internal name>` up to `;` or `<`; inner-class signatures continue with `.Name`.
            let mut rest = text.as_str();
            while let Some(i) = rest.find('L') {
                rest = &rest[i + 1..];
                let end = rest.find([';', '<']).unwrap_or(rest.len());
                if rest[..end].contains('/') || rest[..end].contains('$') {
                    names.push(rest[..end].to_string());
                }
                rest = &rest[end..];
            }
        }
        for name in names {
            let mut current = Some(name);
            while let Some(name) = current.take() {
                let Some(dollar) = name.rfind('$') else { break };
                if w.inner_classes.iter().any(|e| e.inner_class.as_ref() == name) {
                    current = Some(name[..dollar].to_string());
                    continue;
                }
                let class_id = ClassId::from_string(&name.replace('$', "."));
                let Some(symbol) = self.phase.r.class_like(self.session, class_id) else { break };
                let Some(outer) = symbol.class_id().outer() else { break };
                w.inner_classes.push(InnerClass {
                    inner_class: name.clone().into(),
                    outer_class: Some(internal(outer).into()),
                    inner_name: Some(symbol.class_id().short_name().as_str().to_string().into()),
                    access_flags: self.inner_class_flags(symbol),
                });
                current = Some(name[..dollar].to_string());
            }
        }
    }
    fn inner_class_flags(&self, c: ClassSymbol) -> u16 {
        let data = c.data();
        let Some(status) = data.status.get() else { return a::PUBLIC | a::STATIC };
        let mut flags = match status.visibility {
            Visibility::Private | Visibility::PrivateToThis => a::PRIVATE,
            Visibility::Protected | Visibility::ProtectedAndPackage => a::PROTECTED,
            _ => a::PUBLIC,
        };
        if !status.has(sf::INNER) {
            flags |= a::STATIC;
        }
        match data.like {
            ClassLikeKind::Class(ClassKind::Interface) => flags |= a::INTERFACE | a::ABSTRACT,
            ClassLikeKind::Class(ClassKind::AnnotationClass) => flags |= a::INTERFACE | a::ABSTRACT | a::ANNOTATION,
            ClassLikeKind::Class(ClassKind::EnumClass) => flags |= a::ENUM | self.enum_modality_flags(c),
            _ => match status.modality {
                Modality::Final => flags |= a::FINAL,
                Modality::Abstract | Modality::Sealed => flags |= a::ABSTRACT,
                Modality::Open => {}
            },
        }
        flags
    }
    /// Enum classes are final unless an entry has a body, and abstract with abstract members.
    fn enum_modality_flags(&self, c: ClassSymbol) -> u16 {
        let ktrs_sema::symbols::Origin::Source { file, decl, .. } = c.data().origin else { return a::FINAL };
        let hir = self.phase.r.hir_file(file);
        let DeclKind::Class(class) = &hir.decl(decl).kind else { return a::FINAL };
        let mut entry_bodies = false;
        let mut abstract_members = false;
        for &m in &class.declarations {
            let member = hir.decl(m);
            match &member.kind {
                DeclKind::EnumEntry { initializer: Some(code), .. } => {
                    // Entries with only arguments are anonymous objects too; a body has members.
                    if let ktrs_sema::hir::ExprKind::AnonymousObject(object) = hir.body(code.body).expr(code.root).kind {
                        if let DeclKind::AnonymousObject(body) = &hir.body(code.body).decl(object).kind {
                            entry_bodies |= body
                                .declarations
                                .iter()
                                .any(|&d| !matches!(hir.body(code.body).decl(d).kind, DeclKind::Constructor(_)));
                        }
                    }
                }
                DeclKind::Function(_) | DeclKind::Property(_) => {
                    abstract_members |= member.modifiers.has(ktrs_sema::hir::Modifiers::ABSTRACT);
                }
                _ => {}
            }
        }
        if abstract_members {
            a::ABSTRACT
        } else if entry_bodies {
            0
        } else {
            a::FINAL
        }
    }
    /// Whether a type needs a generic Signature (after alias expansion; arrays only through
    /// their element).
    fn generic(&self, t: TypeId) -> bool {
        let t = self.jvm_top(expand_aliases(self.phase.r, self.session, t));
        match t.kind() {
            TypeKind::TypeParameter { .. } => true,
            TypeKind::Class { class, args, .. } if class.as_string() == "kotlin/Array" => {
                args.first().and_then(|a| a.type_or_none()).is_some_and(|e| self.generic(e))
            }
            TypeKind::Class { args, .. } => !args.is_empty(),
            TypeKind::Flexible { lower, .. } => self.generic(*lower),
            TypeKind::DefinitelyNotNull { original } => self.generic(*original),
            _ => false,
        }
    }
    /// Nullability annotations follow the JVM type (an unboxed primitive gets none).
    fn nullable_annotation(&self, annotations: &mut Annotations<'static>, t: TypeId) {
        let jvm = self.jvm_top(t);
        if jvm != t && descriptor(jvm, false, false).is_ok_and(|d| d.len() == 1) {
            return; // an inline class over a primitive
        }
        nullable_annotation(annotations, if jvm == t { t } else { inline_class_reference(t) });
    }
    /// kotlin-noarg / kotlin-jpa (`FirNoArgConstructorGenerator`): a class matching the
    /// no-arg annotations without a constructor callable with no arguments gets a hidden one.
    fn needs_no_arg_constructor(&self, c: ClassSymbol, kind: ClassKind, status: Status) -> bool {
        let config = &self.phase.r.session(self.session).plugins.config;
        if config.no_arg_annotations.is_empty() || kind != ClassKind::Class || status.has(sf::INNER) {
            return false;
        }
        let predicate = crate::plugins::noarg::predicate(&config.no_arg_annotations);
        if !crate::plugins::predicates::matches(self.phase.r, self.session, &predicate, c) {
            return false;
        }
        let constructors = crate::java::facade::class_members(c).map(|m| m.constructors.clone()).unwrap_or_default();
        // A constructor whose parameters all have defaults already has a JVM `()V` overload.
        !constructors.iter().any(|k| {
            k.data().signature.get().is_some_and(|s| s.value_parameters.iter().all(|p| p.has_default))
        })
    }
    /// Private, or nested in a private class.
    pub(super) fn effectively_private(&self, c: ClassSymbol) -> bool {
        let mut id = Some(c.class_id());
        while let Some(current) = id {
            let private = self.phase.r.class_like(self.session, current).and_then(|k| k.data().status.get().copied()).is_some_and(|s| {
                matches!(s.visibility, Visibility::Private | Visibility::PrivateToThis)
            });
            if private {
                return true;
            }
            id = current.outer();
        }
        false
    }
    /// A data class generates no equals/hashCode/toString a superclass declares final.
    fn final_in_superclass(&self, c: ClassSymbol, name: &str, arity: usize) -> bool {
        let scope = self.phase.scope_session(self.session).unsubstituted_scope(c);
        let name = ktrs_sema::name::Name::new(name);
        crate::member_scopes::prewarm(scope, crate::member_scopes::OverriddenKind::Function, name);
        let mut found = false;
        scope.process_functions_by_name(name, &mut |f| {
            let original = crate::member_scopes::unwrap_fake_overrides(f);
            let from_any = original.data().dispatch_class.is_some_and(|id| id.as_string() == "kotlin/Any");
            found |= !from_any
                && original.data().dispatch_class != Some(c.class_id())
                && original.data().signature.get().is_some_and(|s| s.value_parameters.len() == arity)
                && original.data().status.get().is_some_and(|s| s.modality == Modality::Final);
        });
        found
    }
    fn extends_sealed(&self, c: ClassSymbol) -> bool {
        c.data().supertypes.get().is_some_and(|supers| {
            supers.iter().any(|t| {
                t.class_id()
                    .and_then(|id| self.phase.r.class_like(self.session, id))
                    .and_then(|s| s.data().status.get().copied())
                    .is_some_and(|s| s.modality == Modality::Sealed)
            })
        })
    }
    fn in_private_class(&self, c: CallableSymbol) -> bool {
        let mut class = c.data().dispatch_class;
        while let Some(id) = class {
            let private = self.phase.r.class_like(self.session, id).and_then(|k| k.data().status.get().copied()).is_some_and(|s| {
                matches!(s.visibility, Visibility::Private | Visibility::PrivateToThis)
            });
            if private {
                return true;
            }
            class = id.outer();
        }
        false
    }
    fn outer_is_interface(&self, c: ClassSymbol) -> bool {
        c.class_id()
            .outer()
            .and_then(|o| self.phase.r.class_like(self.session, o))
            .is_some_and(|o| {
                matches!(o.data().like, ClassLikeKind::Class(ClassKind::Interface | ClassKind::AnnotationClass))
            })
    }
    fn delegate_type(&self, c: CallableSymbol) -> Result<TypeId, String> {
        let ktrs_sema::symbols::Origin::Source {
            session,
            file,
            decl,
        } = c.data().origin
        else {
            return Err("delegate source declaration missing".into());
        };
        let DeclKind::Property(p) = &self.file.decl(decl).kind else {
            return Err("delegate property missing".into());
        };
        let code = p.delegate.ok_or("delegate expression missing")?;
        if self.phase.resolved(file, code.body).is_none() {
            let (_, file_idx) = self.phase.r.file_loc(file);
            let rs = self.phase.r.session(session);
            let mut path = Vec::new();
            let mut parent = rs.parents[file_idx as usize][decl.idx()];
            while let Some(p) = parent {
                path.push(p);
                parent = rs.parents[file_idx as usize][p.idx()];
            }
            path.reverse();
            let mut resolver =
                crate::body::transformer::BodyResolver::new(self.phase, session, file_idx, false);
            resolver.enter_file();
            resolver.resolve_along_designation(&path, decl);
        }
        let resolved = self
            .phase
            .resolved(file, code.body)
            .ok_or("delegate inference did not publish a body")?;
        resolved
            .arena
            .expr(resolved.root)
            .ty
            .ok_or("delegate inference did not produce a type".into())
    }
    /// The inline-class mangling suffix of a function (receiver and value parameters, the
    /// continuation of a suspend function, and the return type of a class member).
    fn callable_mangling(&self, c: CallableSymbol) -> Option<String> {
        let data = c.data();
        let signature = data.signature.get()?;
        let params: Vec<TypeId> =
            signature.receiver.into_iter().chain(signature.value_parameters.iter().map(|p| p.ty)).collect();
        let member_return = data.dispatch_class.map(|_| crate::body::implicit::return_type(self.phase, c));
        let suspend = data.status.get().is_some_and(|s| s.has(sf::SUSPEND));
        self.mangling_suffix(&params, suspend, member_return)
    }
    /// Constructors taking inline classes are private behind a public synthetic overload
    /// with a trailing DefaultConstructorMarker.
    fn constructor_hidden_by_inline_classes(&self, c: CallableSymbol) -> bool {
        c.data().signature.get().is_some_and(|s| s.value_parameters.iter().any(|p| self.requires_inline_mangling(p.ty)))
    }
    /// Internal class members get `$<module>` appended unless @PublishedApi or @JvmName.
    fn mangle_internal(&self, name: String, c: CallableSymbol, accessor: Option<CallableSymbol>) -> String {
        let annotations = |s: CallableSymbol| s.data().annotations.get().map(|a| a.as_ref()).unwrap_or(&[]);
        let status = accessor.or(Some(c)).and_then(|s| s.data().status.get().copied());
        let renamed = accessor.or(Some(c)).is_some_and(|s| has_annotation(annotations(s), "kotlin/jvm/JvmName"));
        if status.is_some_and(|s| s.visibility == Visibility::Internal)
            && c.data().dispatch_class.is_some()
            && !renamed
            && !has_annotation(annotations(c), "kotlin/PublishedApi")
        {
            // NameUtils.sanitizeAsJavaIdentifier: non-letters/digits become `_`.
            let module: String = self.module.chars().map(|ch| if ch.is_alphanumeric() { ch } else { '_' }).collect();
            format!("{name}${module}")
        } else {
            name
        }
    }
    fn has_body(&self, c: CallableSymbol) -> bool {
        match c.data().origin {
            ktrs_sema::symbols::Origin::Source { decl, .. } => match &self.file.decl(decl).kind {
                DeclKind::Function(f) => f.body.is_some(),
                DeclKind::PropertyAccessor(a) => a.body.is_some(),
                _ => false,
            },
            _ => false,
        }
    }
    fn method(
        &self,
        c: CallableSymbol,
        static_: bool,
        interface: bool,
    ) -> Result<(MethodWriter, Vec<ValueParam>), String> {
        let data = c.data();
        let status = *data.status.get().ok_or("callable status missing")?;
        let signature = data.signature.get().ok_or("callable signature missing")?;
        let constructor = c.kind() == CallableKind::Constructor;
        let jvm_name = annotation_string(data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]), "kotlin/jvm/JvmName");
        let name = if constructor {
            "<init>".into()
        } else {
            match jvm_name {
                Some(n) => n,
                None => {
                    let base = c.name().as_str().to_string();
                    match self.callable_mangling(c) {
                        Some(suffix) => format!("{base}-{suffix}"),
                        None => base,
                    }
                }
            }
        };
        let name = if constructor { name } else { self.mangle_internal(name, c, None) };
        let mut flags = visibility(status.visibility);
        if static_ {
            flags |= a::STATIC | a::FINAL;
        } else if !constructor && status.modality == Modality::Final && !interface {
            flags |= a::FINAL;
        }
        if !constructor
            && (status.modality == Modality::Abstract || (interface && !self.has_body(c)))
        {
            flags |= a::ABSTRACT;
        }
        if status.has(sf::EXTERNAL) {
            flags |= a::NATIVE;
        }
        if signature
            .value_parameters
            .last()
            .is_some_and(|p| p.vararg_element.is_some())
        {
            flags |= a::VARARGS;
        }
        let mut params = signature.context_parameters.to_vec();
        if let Some(receiver) = signature.receiver {
            params.push(ValueParam {
                name: ktrs_sema::name::Name::new("$this"),
                ty: receiver,
                vararg_element: None,
                has_default: false,
                is_crossinline: false,
                is_noinline: false,
                symbol: None,
            });
        }
        params.extend(signature.value_parameters.iter().cloned());
        let mut descriptor_ = String::from("(");
        if constructor {
            if let Some(owner) = data
                .dispatch_class
                .and_then(|id| self.phase.r.class_like(self.session, id))
            {
                if owner.data().status.get().is_some_and(|s| s.has(sf::INNER)) {
                    let outer = owner
                        .class_id()
                        .outer()
                        .ok_or("inner class outer missing")?;
                    descriptor_.push_str(&format!("L{};", internal(outer)));
                }
            }
        }
        let mut generic_sig = self.type_parameters_signature(&data.type_parameters)?;
        generic_sig.push('(');
        for param in &params {
            descriptor_.push_str(&descriptor(self.jvm_top(param.ty), false, false)?);
            generic_sig.push_str(&self.type_signature(param.ty, Mode::Parameter)?);
        }
        if status.has(sf::SUSPEND) {
            descriptor_.push_str("Lkotlin/coroutines/Continuation;");
            generic_sig.push_str("Lkotlin/coroutines/Continuation<-");
            generic_sig.push_str(&self.boxed_signature(
                crate::body::implicit::return_type(self.phase, c),
                Mode::Parameter,
            )?);
            generic_sig.push_str(">;");
        }
        descriptor_.push(')');
        generic_sig.push(')');
        let ret = if constructor {
            "V".into()
        } else if status.has(sf::SUSPEND) {
            "Ljava/lang/Object;".into()
        } else {
            descriptor(
                self.jvm_top(crate::body::implicit::return_type(self.phase, c)),
                bridges::boxed_return(self, c),
                true,
            )?
        };
        descriptor_.push_str(&ret);
        if constructor {
            generic_sig.push('V');
        } else if status.has(sf::SUSPEND) {
            generic_sig.push_str("Ljava/lang/Object;");
        } else {
            generic_sig.push_str(&self.return_signature(crate::body::implicit::return_type(
                self.phase, c,
            ))?);
        }
        if data.type_parameters.iter().any(|p| p.data().is_reified) {
            flags |= a::SYNTHETIC;
        }
        // An inner class constructor's Signature leaves out the outer-instance parameter; it
        // is written when an outer class is generic.
        let inner_constructor = constructor && descriptor_.starts_with("(L") && data
            .dispatch_class
            .and_then(|id| self.phase.r.class_like(self.session, id))
            .is_some_and(|o| {
                o.data().status.get().is_some_and(|s| s.has(sf::INNER))
                    && o.data().type_parameters.iter().any(|t| t.data().owner.get() != Some(&ktrs_sema::symbols::TypeParamOwner::Class(o)))
            });
        let mut m = MethodWriter::new(name, descriptor_, flags);
        if inner_constructor
            || !data.type_parameters.is_empty()
            || params.iter().any(|v| self.generic(v.ty))
            || (!constructor && self.generic(crate::body::implicit::return_type(self.phase, c)))
            || status.has(sf::SUSPEND)
        {
            m.signature = Some(generic_sig);
        }
        m.annotations =
            self.annotations(data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]))?;
        if !constructor && !status.has(sf::SUSPEND) && ret != "V" {
            let ty = crate::body::implicit::return_type(self.phase, c);
            if bridges::boxed_return(self, c) {
                nullable_annotation(&mut m.annotations, inline_class_reference(ty));
            } else {
                self.nullable_annotation(&mut m.annotations, ty);
            }
        }
        m.invisible_parameter_annotations = params
            .iter()
            .map(|p| {
                let mut a = Annotations::default();
                self.nullable_annotation(&mut a, p.ty);
                a.invisible
            })
            .collect();
        if status.has(sf::SUSPEND) {
            m.annotations.invisible.push(Annotation {
                type_descriptor: "Lorg/jetbrains/annotations/Nullable;".into(),
                elements: Vec::new(),
            });
            m.invisible_parameter_annotations.push(vec![Annotation {
                type_descriptor: "Lorg/jetbrains/annotations/NotNull;".into(),
                elements: Vec::new(),
            }]);
        }
        if data.type_parameters.iter().any(|p| p.data().is_reified) {
            // Synthetic (reified inline) methods carry no nullability annotations.
            m.invisible_parameter_annotations.clear();
            m.annotations.invisible.retain(|a| {
                !matches!(a.type_descriptor.as_ref(), "Lorg/jetbrains/annotations/NotNull;" | "Lorg/jetbrains/annotations/Nullable;")
            });
        }
        annotation_support::apply_callable(self.phase, self.session, c, &mut m, &signature.value_parameters)?;
        if self.java_parameters {
            m.parameters = Some(
                params
                    .iter()
                    .map(|p| ktrs_jvm::classfile::MethodParameter {
                        name: Some(p.name.as_str().to_string().into()),
                        access_flags: 0,
                    })
                    .collect(),
            );
        }
        Ok((m, signature.value_parameters.to_vec()))
    }
    fn defaults(
        &self,
        w: &mut ClassWriter,
        c: CallableSymbol,
        m: &MethodWriter,
        static_: bool,
    ) -> Result<(), String> {
        let sig = c.data().signature.get().ok_or("signature missing")?;
        if !sig.value_parameters.iter().any(|p| p.has_default) {
            return Ok(());
        }
        let ctor = c.kind() == CallableKind::Constructor;
        let split = m.descriptor.find(')').ok_or("invalid method descriptor")?;
        let mut desc = String::from("(");
        if !ctor && !static_ {
            desc.push_str(&format!("L{};", w.name));
        }
        desc.push_str(&m.descriptor[1..split]);
        for _ in 0..sig.value_parameters.len().div_ceil(32) {
            desc.push('I');
        }
        desc.push_str(if ctor {
            "Lkotlin/jvm/internal/DefaultConstructorMarker;)V"
        } else {
            "Ljava/lang/Object;)"
        });
        if !ctor {
            desc.push_str(&m.descriptor[split + 1..]);
        }
        w.methods.push(MethodWriter::new(
            if ctor {
                m.name.clone()
            } else {
                format!("{}$default", m.name)
            },
            desc,
            (m.access_flags & !(a::FINAL | a::ABSTRACT | a::VARARGS))
                | a::SYNTHETIC
                | if ctor { 0 } else { a::STATIC },
        ));
        let annotations = c
            .data()
            .annotations
            .get()
            .map(|a| a.as_ref())
            .unwrap_or(&[]);
        if has_annotation(annotations, "kotlin/jvm/JvmOverloads") {
            let mut kept = vec![true; sig.value_parameters.len()];
            for i in (0..sig.value_parameters.len()).rev() {
                if !sig.value_parameters[i].has_default {
                    continue;
                }
                kept[i] = false;
                let mut d = String::from("(");
                for p in &sig.context_parameters {
                    d.push_str(&descriptor(self.jvm_top(p.ty), false, false)?);
                }
                if let Some(r) = sig.receiver {
                    d.push_str(&descriptor(self.jvm_top(r), false, false)?);
                }
                for (p, &keep) in sig.value_parameters.iter().zip(&kept) {
                    if keep {
                        d.push_str(&descriptor(self.jvm_top(p.ty), false, false)?);
                    }
                }
                if c.data().status.get().is_some_and(|s| s.has(sf::SUSPEND)) {
                    d.push_str("Lkotlin/coroutines/Continuation;");
                }
                d.push(')');
                d.push_str(&m.descriptor[split + 1..]);
                let mut overload = MethodWriter::new(&m.name, d, m.access_flags & !a::VARARGS);
                overload.annotations = m.annotations.clone();
                // Parameter annotations of the kept parameters (after context/receiver ones).
                let prefix = sig.context_parameters.len() + usize::from(sig.receiver.is_some());
                let kept_index = |table: &Vec<Vec<Annotation<'static>>>| -> Vec<Vec<Annotation<'static>>> {
                    if table.is_empty() {
                        return Vec::new();
                    }
                    (0..prefix)
                        .chain((0..kept.len()).filter(|&i| kept[i]).map(|i| prefix + i))
                        .map(|i| table.get(i).cloned().unwrap_or_default())
                        .collect()
                };
                overload.invisible_parameter_annotations = kept_index(&m.invisible_parameter_annotations);
                overload.parameter_annotations = kept_index(&m.parameter_annotations);
                w.methods.push(overload);
            }
        } else if ctor && sig.value_parameters.iter().all(|p| p.has_default) {
            w.methods.push(MethodWriter::new(
                "<init>",
                "()V",
                m.access_flags & !a::VARARGS,
            ));
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn callable(
        &self,
        w: &mut ClassWriter,
        meta: &mut Meta,
        functions: &mut Vec<p::Function>,
        properties: &mut Vec<p::Property>,
        c: CallableSymbol,
        static_: bool,
        interface: bool,
    ) -> Result<(), String> {
        self.callable_inner(w, meta, functions, properties, c, static_, interface)
            .map_err(|e| self.locate(e, c.data().origin, c.name().as_str()))
    }
    #[allow(clippy::too_many_arguments)]
    fn callable_inner(
        &self,
        w: &mut ClassWriter,
        meta: &mut Meta,
        functions: &mut Vec<p::Function>,
        properties: &mut Vec<p::Property>,
        c: CallableSymbol,
        static_: bool,
        interface: bool,
    ) -> Result<(), String> {
        self.reject_plugin_dependencies(c)?;
        if let Some(signature) = c.data().signature.get() {
            for t in signature.receiver.iter().chain(signature.value_parameters.iter().map(|p| &p.ty)) {
                self.reject_plugin_type(*t)?;
            }
        }
        self.reject_plugin_type(crate::body::implicit::return_type(self.phase, c))?;
        let data = c.data();
        let status = *data.status.get().ok_or("status missing")?;
        // Header mode emits no JVM members for private declarations, including members of
        // private classes.
        let hidden = matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis) || self.in_private_class(c);
        let static_ = static_
            || (data
                .annotations
                .get()
                .is_some_and(|a| has_annotation(a, "kotlin/jvm/JvmStatic"))
                && data
                    .dispatch_class
                    .and_then(|id| self.phase.r.class_like(self.session, id))
                    .is_some_and(|c| {
                        c.data().like == ClassLikeKind::Class(ClassKind::Object)
                            && !c.data().status.get().is_some_and(|s| s.has(sf::COMPANION))
                    }));

        // Members of a (non-companion) object keep their backing fields static.
        let in_object = data
            .dispatch_class
            .and_then(|id| self.phase.r.class_like(self.session, id))
            .is_some_and(|c| {
                c.data().like == ClassLikeKind::Class(ClassKind::Object)
                    && !c.data().status.get().is_some_and(|s| s.has(sf::COMPANION))
            });
        if c.kind() == CallableKind::Property {
            let ty = crate::body::implicit::return_type(self.phase, c);
            let name = c.name().as_str();
            let sig = data.signature.get().ok_or("property signature missing")?;
            let jvm_field = status.has(sf::CONST)
                || has_annotation(
                    data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]),
                    "kotlin/jvm/JvmField",
                );
            let delegate_type = if status.has(sf::DELEGATED) {
                Some(self.delegate_type(c)?)
            } else {
                None
            };
            let accessors = data.accessors.get().copied().unwrap_or_default();
            let setter = accessors.setter;
            let private_setter = setter.and_then(|s| s.data().status.get()).is_some_and(|s| {
                matches!(
                    s.visibility,
                    Visibility::Private | Visibility::PrivateToThis
                )
            });
            let property_annotations =
                annotation_support::property_annotations(self.phase, self.session, c)?;
            let retained = |values: &[ktrs_sema::symbols::AnnotationValue]| {
                annotation_support::retained(self.phase, self.session, values)
            };
            let own_annotations = retained(&property_annotations.property)?;
            let field_annotations = retained(&property_annotations.field)?;
            let getter_annotations = retained(&property_annotations.getter)?;
            let setter_annotations = retained(&property_annotations.setter)?;
            let has_annotations = !own_annotations.is_empty() || !field_annotations.is_empty();
            let mut prop = p::Property {
                name: meta.string(name),
                flags: nondefault(property_flags(bridges::inherited_return_value_status(self, c)) | i32::from(has_annotations), 518),
                return_type: Some(meta.ty(ty)?),
                receiver_type: sig.receiver.map(|t| meta.ty(t)).transpose()?,
                type_parameter: meta.parameters(&data.type_parameters)?,
                ..Default::default()
            };
            // FirElementSerializer.propertyProto: accessor flags are written only when they
            // differ from the property's own (annotations/visibility/modality) flags.
            let default_accessor = common(status, has_annotations);
            let accessor_decl = |accessor: Option<DeclId>| {
                accessor.and_then(|d| match &self.file.decl(d).kind {
                    DeclKind::PropertyAccessor(a) => Some(!a.is_default),
                    _ => None,
                })
            };
            let source_decl = match data.origin {
                ktrs_sema::symbols::Origin::Source { decl, .. } => match &self.file.decl(decl).kind {
                    DeclKind::Property(p) => Some(p),
                    _ => None,
                },
                _ => None,
            };
            // getAccessorFlags/isDefaultAccessor: modality is the property's; an accessor is
            // default when it has no body, the property's visibility and no modifiers.
            let accessor_flags = |symbol: Option<CallableSymbol>, has_body: Option<bool>, annotated: bool| {
                let mut accessor_status = symbol.and_then(|s| s.data().status.get().copied()).unwrap_or(status);
                accessor_status.modality = status.modality;
                let not_default = status.has(sf::DELEGATED)
                    || has_body.unwrap_or(false)
                    || accessor_status.visibility != status.visibility
                    || accessor_status.has(sf::EXTERNAL)
                    || accessor_status.has(sf::INLINE);
                let mut flags = common(accessor_status, annotated) | mf::IS_NOT_DEFAULT.to_flags(i32::from(not_default));
                if accessor_status.has(sf::EXTERNAL) {
                    flags |= mf::IS_EXTERNAL_ACCESSOR.to_flags(1);
                }
                if accessor_status.has(sf::INLINE) {
                    flags |= mf::IS_INLINE_ACCESSOR.to_flags(1);
                }
                flags
            };
            let getter_flags = accessor_flags(
                accessors.getter,
                accessor_decl(source_decl.and_then(|p| p.getter)),
                !getter_annotations.is_empty(),
            );
            if getter_flags != default_accessor {
                prop.getter_flags = Some(getter_flags);
            }
            if status.has(sf::IS_VAR) {
                // Retained `@setparam:` annotations also make the setter non-default.
                let setter_parameter_annotations = retained(&property_annotations.setter_parameter)?;
                let mut setter_flags = accessor_flags(
                    setter,
                    accessor_decl(source_decl.and_then(|p| p.setter)),
                    !setter_annotations.is_empty(),
                );
                if !setter_parameter_annotations.is_empty() {
                    setter_flags |= mf::IS_NOT_DEFAULT.to_flags(1);
                }
                if setter_flags != default_accessor {
                    prop.setter_flags = Some(setter_flags);
                }
                if mf::IS_NOT_DEFAULT.get(setter_flags) {
                    let setter = setter.ok_or("setter missing")?;
                    // The implicit `<set-?>` of a property with an inferred type is typed by body
                    // resolution, which headers skip: it has the property's type.
                    let parameters: Vec<ValueParam> = setter
                        .data()
                        .signature
                        .get()
                        .ok_or("setter signature unresolved")?
                        .value_parameters
                        .iter()
                        .map(|p| ValueParam { ty: if p.ty.is_error() { ty } else { p.ty }, ..p.clone() })
                        .collect();
                    let parameters = &parameters;
                    prop.setter_value_parameter =
                        Some(self.values(meta, parameters)?.into_iter().next().ok_or("setter parameter missing")?);
                }
            }
            prop.annotation = self.meta_annotations(meta, &own_annotations)?;
            prop.getter_annotation = self.meta_annotations(meta, &getter_annotations)?;
            prop.setter_annotation = self.meta_annotations(meta, &setter_annotations)?;
            prop.backing_field_annotation = self.meta_annotations(meta, &field_annotations)?;
            prop.extension_receiver_annotation =
                self.meta_annotations(meta, &retained(&property_annotations.receiver)?)?;
            let mut ps = p::JvmPropertySignature::default();
            let source_property = match data.origin {
                ktrs_sema::symbols::Origin::Source { decl, .. } => match &self.file.decl(decl).kind
                {
                    DeclKind::Property(p) => Some(p),
                    _ => None,
                },
                _ => None,
            };
            // The underlying property of a value class always keeps its field.
            let value_underlying = source_property.is_some_and(|p| p.from_parameter.is_some())
                && data
                    .dispatch_class
                    .and_then(|id| self.phase.r.class_like(self.session, id))
                    .is_some_and(|c| c.data().status.get().is_some_and(|s| s.has(sf::VALUE_CLASS)));
            let has_field = !interface
                && sig.receiver.is_none()
                && match data.origin {
                    ktrs_sema::symbols::Origin::Source { decl, .. } => {
                        crate::checkers::targets::has_backing_field(
                            self.tree,
                            crate::checkers::context::Arena::File(self.file),
                            self.file.decl(decl),
                            status.modality == Modality::Abstract,
                        )
                    }
                    _ => false,
                };
            if (has_field || jvm_field) && delegate_type.is_none() {
                let desc = descriptor(self.jvm_top(ty), false, false)?;
                let flags = if jvm_field || status.has(sf::LATEINIT) {
                    visibility(status.visibility)
                } else {
                    a::PRIVATE
                } | if static_ || in_object { a::STATIC } else { 0 }
                    | if status.has(sf::IS_VAR) { 0 } else { a::FINAL };
                // @Volatile / @Transient become field modifiers.
                let field_marks = data.annotations.get().map(|x| x.as_ref()).unwrap_or(&[]).iter().chain(&property_annotations.field);
                let mut flags = flags;
                for mark in field_marks {
                    match mark.class_id.as_string().as_str() {
                        "kotlin/jvm/Volatile" | "kotlin/concurrent/Volatile" => flags |= a::VOLATILE,
                        "kotlin/jvm/Transient" => flags |= a::TRANSIENT,
                        _ => {}
                    }
                }
                let mut field = FieldWriter::new(name, &desc, flags);
                if self.generic(ty) {
                    // IrTypeMapper.mapFieldSignature: var fields map like parameters.
                    let mode = if status.has(sf::IS_VAR) { Mode::Parameter } else { Mode::Return };
                    field.signature = Some(self.type_signature(ty, mode)?);
                }
                field.constant_value = data
                    .constant
                    .get()
                    .and_then(|x| x.as_ref())
                    .map(|c| constant(c))
                    .transpose()?;
                if !status.has(sf::LATEINIT) {
                    self.nullable_annotation(&mut field.annotations, ty);
                }
                annotation_support::merge(&mut field.annotations, self.annotations(&property_annotations.field)?);
                // Header mode drops private properties' fields, except constructor properties
                // and consts.
                if !hidden
                    || status.has(sf::CONST)
                    || value_underlying
                {
                    w.fields.push(field);
                    ps.field = Some(p::JvmFieldSignature::default());
                }
            }
            if !jvm_field && !hidden {
                let is_boolean = name.starts_with("is")
                    && name
                        .as_bytes()
                        .get(2)
                        .is_some_and(|c| c.is_ascii_uppercase());
                let capital = capitalize(name);
                let accessors = data.accessors.get().copied().unwrap_or_default();
                let annotation_class = data
                    .dispatch_class
                    .and_then(|id| self.phase.r.class_like(self.session, id))
                    .is_some_and(|c| {
                        c.data().like == ClassLikeKind::Class(ClassKind::AnnotationClass)
                    });
                let getter = accessors
                    .getter
                    .and_then(|s| s.data().annotations.get())
                    .and_then(|a| annotation_string(a, "kotlin/jvm/JvmName"))
                    .unwrap_or_else(|| {
                        if annotation_class {
                            name.to_string()
                        } else if is_boolean {
                            name.to_string()
                        } else {
                            format!("get{capital}")
                        }
                    });
                let renamed = |a: Option<CallableSymbol>| {
                    a.and_then(|s| s.data().annotations.get()).and_then(|x| annotation_string(x, "kotlin/jvm/JvmName")).is_some()
                };
                let member_return = data.dispatch_class.map(|_| ty);
                let getter = match self.mangling_suffix(&sig.receiver.into_iter().collect::<Vec<_>>(), false, member_return) {
                    Some(suffix) if !renamed(accessors.getter) => format!("{getter}-{suffix}"),
                    _ => getter,
                };
                let getter = self.mangle_internal(getter, c, accessors.getter);
                let prefix = sig
                    .receiver
                    .map(|r| descriptor(self.jvm_top(r), false, false))
                    .transpose()?
                    .unwrap_or_default();
                let mut flags = visibility(status.visibility)
                    | if static_ { a::STATIC } else { 0 }
                    | if status.modality == Modality::Final && !interface {
                        a::FINAL
                    } else {
                        0
                    };
                // In an interface, an accessor with a body is a default method.
                let body = |accessor: Option<DeclId>| {
                    accessor.is_some_and(|d| matches!(&self.file.decl(d).kind, DeclKind::PropertyAccessor(a) if !a.is_default))
                };
                let setter_flags = if (interface && !body(source_property.and_then(|p| p.setter)))
                    || status.modality == Modality::Abstract
                {
                    flags | a::ABSTRACT
                } else {
                    flags
                };
                if (interface && !body(source_property.and_then(|p| p.getter))) || status.modality == Modality::Abstract {
                    flags |= a::ABSTRACT;
                }
                // VALUE_FOR_ANNOTATION: KClass (also as an array element) is java.lang.Class.
                let for_annotation = |s: String| {
                    if annotation_class { s.replace("Lkotlin/reflect/KClass", "Ljava/lang/Class") } else { s }
                };
                // An override of a generic (reference-typed) member returns the boxed type.
                let boxed = bridges::boxed_return(self, c);
                let desc = for_annotation(format!("({prefix}){}", descriptor(self.jvm_top(ty), boxed, false)?));
                let mut gm = MethodWriter::new(&getter, &desc, flags);
                if boxed {
                    nullable_annotation(&mut gm.annotations, inline_class_reference(ty));
                } else if !annotation_class {
                    self.nullable_annotation(&mut gm.annotations, ty);
                }
                annotation_support::merge(&mut gm.annotations, self.annotations(&property_annotations.getter)?);
                if self.generic(ty) || sig.receiver.is_some_and(|r| self.generic(r)) {
                    gm.signature = Some(for_annotation(format!(
                        "{}({}){}",
                        self.type_parameters_signature(&data.type_parameters)?,
                        sig.receiver
                            .map(|r| self.type_signature(r, Mode::Parameter))
                            .transpose()?
                            .unwrap_or_default(),
                        self.type_signature(ty, Mode::Return)?
                    )));
                }
                if let Some(receiver) = sig.receiver {
                    let mut anns = Annotations::default();
                    self.nullable_annotation(&mut anns, receiver);
                    annotation_support::merge(&mut anns, self.annotations(&property_annotations.receiver)?);
                    gm.parameter_annotations.push(anns.visible);
                    gm.invisible_parameter_annotations.push(anns.invisible);
                }
                w.methods.push(gm);
                ps.getter = Some(meta.method_sig(&getter, &desc));
                if status.has(sf::IS_VAR) {
                    let setter = accessors
                        .setter
                        .and_then(|s| s.data().annotations.get())
                        .and_then(|a| annotation_string(a, "kotlin/jvm/JvmName"))
                        .unwrap_or_else(|| {
                            format!("set{}", if is_boolean { &name[2..] } else { &capital })
                        });
                    let setter = match self.mangling_suffix(&sig.receiver.into_iter().chain([ty]).collect::<Vec<_>>(), false, None) {
                        Some(suffix) if !renamed(accessors.setter) => format!("{setter}-{suffix}"),
                        _ => setter,
                    };
                    let setter = self.mangle_internal(setter, c, accessors.setter);
                    let desc = format!("({prefix}{})V", descriptor(self.jvm_top(ty), false, false)?);
                    // The setter has its own visibility (`protected set`).
                    let setter_visibility = accessors
                        .setter
                        .and_then(|s| s.data().status.get())
                        .map_or(setter_flags & (a::PUBLIC | a::PROTECTED | a::PRIVATE), |s| visibility(s.visibility));
                    let setter_flags = (setter_flags & !(a::PUBLIC | a::PROTECTED | a::PRIVATE)) | setter_visibility;
                    let mut sm = MethodWriter::new(&setter, &desc, setter_flags);
                    annotation_support::merge(&mut sm.annotations, self.annotations(&property_annotations.setter)?);
                    if let Some(receiver) = sig.receiver {
                        let mut anns = self.annotations(&property_annotations.receiver)?;
                        self.nullable_annotation(&mut anns, receiver);
                        sm.parameter_annotations.push(anns.visible);
                        sm.invisible_parameter_annotations.push(anns.invisible);
                    }
                    let mut anns = self.annotations(&property_annotations.setter_parameter)?;
                    self.nullable_annotation(&mut anns, ty);
                    sm.parameter_annotations.push(anns.visible);
                    sm.invisible_parameter_annotations.push(anns.invisible);
                    if self.generic(ty) || sig.receiver.is_some_and(|r| self.generic(r)) {
                        sm.signature = Some(format!(
                            "{}({}{})V",
                            self.type_parameters_signature(&data.type_parameters)?,
                            sig.receiver.map(|r| self.type_signature(r, Mode::Parameter)).transpose()?.unwrap_or_default(),
                            self.type_signature(ty, Mode::Parameter)?
                        ));
                    }
                    if !accessors
                        .setter
                        .and_then(|s| s.data().status.get())
                        .is_some_and(|s| {
                            matches!(
                                s.visibility,
                                Visibility::Private | Visibility::PrivateToThis
                            )
                        })
                    {
                        w.methods.push(sm);
                    }
                    if !private_setter {
                        ps.setter = Some(meta.method_sig(&setter, &desc));
                    }
                }
            }
            if let Some(delegate) = delegate_type {
                let field_name = format!("{name}$delegate");
                let desc = descriptor(delegate, false, false)?;
                let mut field = FieldWriter::new(
                    &field_name,
                    &desc,
                    a::PRIVATE | a::FINAL | if static_ || in_object { a::STATIC } else { 0 },
                );
                self.nullable_annotation(&mut field.annotations, delegate);
                w.fields.push(field);
                ps.field = Some(p::JvmFieldSignature {
                    name: Some(meta.string(&field_name)),
                    desc: Some(meta.string(&desc)),
                });
            }
            // requiresPropertySignature: the field descriptor unless the class id rebuilds it.
            if let Some(field) = ps.field.as_mut().filter(|_| delegate_type.is_none()) {
                let desc = descriptor(self.jvm_top(ty), false, false)?;
                let default = match ty.lower_bound_if_flexible().kind() {
                    TypeKind::Class { class, .. } => Some(crate::library::jvm_names::map_class(&class.as_string())),
                    _ => None,
                };
                if default.as_deref() != Some(desc.as_str()) {
                    field.desc = Some(meta.string(&desc));
                }
            }
            // The `$annotations` marker exists for any property-targeted annotation, even a
            // source-retained one (it then carries none).
            let marker_annotations = self.annotations(&property_annotations.property)?;
            if !property_annotations.property.is_empty() {
                let name = format!("get{}$annotations", capitalize(name));
                let desc = format!(
                    "({})V",
                    sig.receiver
                        .map(|r| descriptor(self.jvm_top(r), false, false))
                        .transpose()?
                        .unwrap_or_default()
                );
                let mut marker =
                    MethodWriter::new(&name, &desc, a::PUBLIC | a::STATIC | a::SYNTHETIC);
                marker.annotations = marker_annotations;
                marker.deprecated = true;
                w.methods.push(marker);
                ps.synthetic_method = Some(meta.method_sig(&name, &desc));
            }
            // Header mode records no JVM members for private properties.
            if hidden && !status.has(sf::CONST) && !value_underlying {
                ps = p::JvmPropertySignature::default();
            }
            // Const/@JvmField properties of interface companions live on the interface.
            let in_interface_companion = data
                .dispatch_class
                .and_then(|id| self.phase.r.class_like(self.session, id))
                .is_some_and(|c| c.data().status.get().is_some_and(|s| s.has(sf::COMPANION)) && self.outer_is_interface(c));
            if in_interface_companion && has_annotation(data.annotations.get().map(|a| a.as_ref()).unwrap_or(&[]), "kotlin/jvm/JvmField") {
                ps = p::JvmPropertySignature::default();
                prop.jvm_flags = Some(mf::IS_MOVED_FROM_INTERFACE_COMPANION.to_flags(1));
            }
            if ps != p::JvmPropertySignature::default() {
                prop.jvm_property_signature = Some(ps);
            }
            properties.push(prop);
            let slot = Slot::Property(properties.len() - 1);
            if header_mode_moves(status, data.dispatch_class.is_some()) {
                meta.late.push((slot, MemberKey::property(name, sig.receiver.is_some(), data.type_parameters.len())));
            } else {
                meta.order.push(slot);
            }
        } else if c.kind() == CallableKind::Function {
            let (m, params) = self.method(c, static_, interface)?;
            let sig = data.signature.get().ok_or("signature missing")?;
            let annotations = self.declared_meta_annotations(meta, c)?;
            functions.push(p::Function {
                name: meta.string(c.name().as_str()),
                annotation: annotations.clone(),
                flags: nondefault(function_flags(bridges::inherited_return_value_status(self, c))|i32::from(!annotations.is_empty())|if matches!(data.origin,ktrs_sema::symbols::Origin::Source{decl,..} if self.file.decl(decl).origin==ktrs_sema::hir::DeclOrigin::DataClassMember){mf::MEMBER_KIND.to_flags(3)}else{0}, 6),
                return_type: Some(meta.ty(crate::body::implicit::return_type(self.phase, c))?),
                type_parameter: meta.parameters(&data.type_parameters)?,
                receiver_type: sig.receiver.map(|t| meta.ty(t)).transpose()?,
                value_parameter: self.values(meta, &params)?,
                jvm_method_signature: if hidden {
                    None // header mode emits no JVM method for it
                } else {
                    // JvmSignatureSerializer.methodSignature: only what metadata cannot rebuild.
                    let name = (m.name != c.name().as_str()).then(|| meta.string(&m.name));
                    let ret = crate::body::implicit::return_type(self.phase, c);
                    let desc = requires_function_signature(sig.receiver, &sig.value_parameters, ret, &m.descriptor)
                        .then(|| meta.string(&m.descriptor));
                    (name.is_some() || desc.is_some()).then_some(p::JvmMethodSignature { name, desc })
                },
                ..Default::default()
            });
            let slot = Slot::Function(functions.len() - 1);
            if header_mode_moves(status, data.dispatch_class.is_some()) {
                meta.late.push((
                    slot,
                    MemberKey::function(c.name().as_str(), sig.receiver.is_some(), sig.value_parameters.len(), data.type_parameters.len()),
                ));
            } else {
                meta.order.push(slot);
            }
            if !hidden {
                self.defaults(w, c, &m, static_)?;
                // An overridable suspend function with a body keeps it in a static
                // `$suspendImpl` (the state machine overrides call through).
                let open_owner = data
                    .dispatch_class
                    .and_then(|id| self.phase.r.class_like(self.session, id))
                    .and_then(|o| o.data().status.get().copied())
                    .is_some_and(|s| s.modality != Modality::Final);
                let overridable =
                    !static_ && open_owner && status.modality != Modality::Final && m.access_flags & a::ABSTRACT == 0;
                if status.has(sf::SUSPEND) && overridable && self.has_body(c) {
                    let this = format!("L{};", w.name);
                    // Public in interfaces, package-private in classes.
                    let visibility = if interface { a::PUBLIC } else { 0 };
                    let mut implementation = MethodWriter::new(
                        format!("{}$suspendImpl", m.name),
                        format!("({this}{}", &m.descriptor[1..]),
                        visibility | a::STATIC | a::SYNTHETIC,
                    );
                    implementation.signature = m.signature.as_ref().map(|sig| match sig.find('(') {
                        Some(i) => format!("{}({this}{}", &sig[..i], &sig[i + 1..]),
                        None => sig.clone(),
                    });
                    w.methods.push(implementation);
                }
                w.methods.push(m);
            }
        }
        Ok(())
    }
    /// Metadata value parameters with their retained annotations.
    fn values(&self, meta: &mut Meta, params: &[ValueParam]) -> Result<Vec<p::ValueParameter>, String> {
        let mut out = meta.values(params)?;
        for (proto, param) in out.iter_mut().zip(params) {
            let Some(symbol) = param.symbol else { continue };
            let values = annotation_support::parameter_annotations(self.phase, self.session, symbol)?;
            proto.annotation = self.meta_annotations(meta, &values)?;
            if !proto.annotation.is_empty() {
                proto.flags = Some(proto.flags.unwrap_or(0) | 1);
            }
        }
        Ok(out)
    }
    /// A declaration's own non-source annotations as metadata (AnnotationsInMetadata).
    fn declared_meta_annotations(&self, meta: &mut Meta, c: CallableSymbol) -> Result<Vec<p::Annotation>, String> {
        self.meta_annotations(meta, c.data().annotations.get().map(|a| a.as_ref()).unwrap_or(&[]))
    }
    fn meta_annotations(
        &self,
        meta: &mut Meta,
        values: &[ktrs_sema::symbols::AnnotationValue],
    ) -> Result<Vec<p::Annotation>, String> {
        annotation_support::retained(self.phase, self.session, values)?
            .iter()
            .map(|v| meta.annotation(v))
            .collect()
    }
    fn annotations(
        &self,
        values: &[ktrs_sema::symbols::AnnotationValue],
    ) -> Result<Annotations<'static>, String> {
        annotation_support::annotations(self.phase, self.session, values)
    }
    fn finish(
        &self,
        w: &mut ClassWriter,
        meta: &mut Meta,
        value: Metadata,
        out: &mut Vec<(String, Vec<u8>)>,
    ) -> Result<(), String> {
        // Header mode drops top-level initializers, so facades get no `<clinit>`; classes keep
        // it for their singleton/companion/enum-entry fields.
        let is_class = matches!(value, Metadata::Class(_));
        let annotation = match value {
            Metadata::Class(mut c) => {
                order_class_members(&mut c, meta);
                intern_order::canonicalize_class(&meta.writer, &mut c, &meta.order).annotation(1, &c)
            }
            Metadata::Package(mut p) => {
                intern_order::canonicalize_package(&meta.writer, &mut p, &meta.order).annotation(2, &p)
            }
            Metadata::MultifilePackage(mut p, facade) => {
                let mut a =
                    intern_order::canonicalize_package(&meta.writer, &mut p, &meta.order).annotation(5, &p);
                a.elements
                    .push(("xs".into(), ElementValue::String(facade.into())));
                a
            }
        };
        w.annotations.visible.push(annotation);
        // Nullability annotations are generated after the declared ones.
        let nullability_last = |list: &mut Vec<Annotation<'static>>| {
            list.sort_by_key(|a| {
                matches!(
                    a.type_descriptor.as_ref(),
                    "Lorg/jetbrains/annotations/NotNull;" | "Lorg/jetbrains/annotations/Nullable;"
                )
            })
        };
        for field in &mut w.fields {
            nullability_last(&mut field.annotations.invisible);
        }
        let is_nullability = |a: &Annotation<'static>| {
            matches!(
                a.type_descriptor.as_ref(),
                "Lorg/jetbrains/annotations/NotNull;" | "Lorg/jetbrains/annotations/Nullable;"
            )
        };
        for method in &mut w.methods {
            // Private methods get no nullability annotations.
            if method.access_flags & a::PRIVATE != 0 {
                method.annotations.invisible.retain(|a| !is_nullability(a));
                for table in &mut method.invisible_parameter_annotations {
                    table.retain(|a| !is_nullability(a));
                }
                if method.invisible_parameter_annotations.iter().all(|t| t.is_empty()) {
                    method.invisible_parameter_annotations.clear();
                }
            }
            nullability_last(&mut method.annotations.invisible);
            method.invisible_parameter_annotations.iter_mut().for_each(nullability_last);
        }
        // Delegate initializers survive header mode, so facades with delegates keep theirs.
        let keeps_initializers = is_class || w.fields.iter().any(|f| f.name.ends_with("$delegate"));
        if keeps_initializers
            && w.fields
            .iter()
            .any(|f| f.access_flags & a::STATIC != 0 && f.constant_value.is_none())
            && !w.methods.iter().any(|m| m.name == "<clinit>")
        {
            w.methods
                .push(MethodWriter::new("<clinit>", "()V", a::STATIC));
        }
        self.complete_inner_classes(w);
        w.inner_classes
            .sort_by(|a, b| a.inner_class.cmp(&b.inner_class));
        let bytes = w.write().map_err(|e| e.to_string())?;
        out.push((format!("{}.class", w.name), bytes));
        Ok(())
    }
}

#[derive(Default)]
struct Meta {
    writer: ktrs_jvm::metadata::writer::MetadataWriter,
    params: Vec<TypeParamId>,
    /// Declaration order of the protobuf's members; the string table is rebuilt from it.
    order: Vec<Slot>,
    /// Class members kotlinc serializes after the declared ones, in comparator order.
    late: Vec<(Slot, MemberKey)>,
    /// Class lookup for inner-class types (`outerType`).
    classes: Option<(&'static crate::session::Resolver, SessionId)>,
    /// Type parameters of the declaration being serialized by this serializer itself
    /// (`currentDeclaration.typeParameters`), written as `typeParameterName`.
    by_name: Vec<TypeParamId>,
}

/// In header mode kotlinc's `collectDeclarations` does not find private class members among
/// the class's declarations, so they follow the declared ones in `FirCallableDeclarationComparator`
/// order (kind priority, name, receiver presence, parameter and type-parameter counts).
fn header_mode_moves(status: Status, member: bool) -> bool {
    member && matches!(status.visibility, Visibility::Private | Visibility::PrivateToThis)
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct MemberKey {
    priority: u8,
    name: String,
    receiver: bool,
    value_parameters: usize,
    type_parameters: usize,
}
impl MemberKey {
    fn function(name: &str, receiver: bool, value_parameters: usize, type_parameters: usize) -> Self {
        MemberKey { priority: 3, name: name.into(), receiver, value_parameters, type_parameters }
    }
    fn property(name: &str, receiver: bool, type_parameters: usize) -> Self {
        MemberKey { priority: 5, name: name.into(), receiver, value_parameters: 0, type_parameters }
    }
}

/// Puts `cp`'s member lists in kotlinc's serialization order (declared, then `meta.late`) and
/// leaves `meta.order` indexing the reordered lists.
fn order_class_members(cp: &mut p::Class, meta: &mut Meta) {
    let mut late = std::mem::take(&mut meta.late);
    late.sort_by(|a, b| a.1.cmp(&b.1));
    let slots: Vec<Slot> = meta.order.iter().copied().chain(late.into_iter().map(|(s, _)| s)).collect();
    let mut functions = Vec::new();
    let mut properties = Vec::new();
    let mut nested = Vec::new();
    let mut order = Vec::new();
    for slot in slots {
        match slot {
            Slot::Function(i) => {
                functions.push(std::mem::take(&mut cp.function[i]));
                order.push(Slot::Function(functions.len() - 1));
            }
            Slot::Property(i) => {
                properties.push(std::mem::take(&mut cp.property[i]));
                order.push(Slot::Property(properties.len() - 1));
            }
            Slot::NestedClass(i) => {
                nested.push(cp.nested_class_name[i]);
                order.push(Slot::NestedClass(nested.len() - 1));
            }
            other => order.push(other),
        }
    }
    cp.function = functions;
    cp.property = properties;
    cp.nested_class_name = nested;
    meta.order = order;
}
impl Meta {
    fn new(r: &'static crate::session::Resolver, session: SessionId) -> Self {
        Meta { classes: Some((r, session)), ..Default::default() }
    }
    fn string(&mut self, s: &str) -> i32 {
        self.writer.string(s)
    }
    fn register(&mut self, ps: &[TypeParamId]) {
        for &p in ps {
            if !self.params.contains(&p) {
                self.params.push(p);
            }
        }
    }
    fn ty(&mut self, t: TypeId) -> Result<p::Type, String> {
        // typeProto: the expanded type, with the alias form as `abbreviatedType`.
        let (t, abbreviation) = match self.classes {
            Some((r, session)) if is_alias(r, session, t) => {
                (r.fully_expanded_type(session, t, &|a| r.alias_expansion(a)), Some(t))
            }
            _ => (t, t.attrs().abbreviation),
        };
        // A suspend function type is written as its runtime FunctionN+1 type, flagged suspend.
        let (t, suspend) = match suspend_function_as_plain(t) {
            Some(plain) => (plain, true),
            None => (t, false),
        };
        let mut out = self.ty_unabbreviated(t)?;
        if suspend {
            out.flags = Some(mf::SUSPEND_TYPE.to_flags(1));
        }
        out.annotation = self.type_annotations(t)?;
        if let Some(alias) = abbreviation {
            if let TypeKind::Class { class, args, nullable } = alias.kind() {
                let mut a = p::Type { type_alias_name: Some(self.writer.class_name(class.as_string())), ..Default::default() };
                for arg in args {
                    a.argument.push(self.type_argument(arg)?);
                }
                if *nullable {
                    a.nullable = Some(true);
                }
                out.abbreviated_type = Some(Box::new(a));
            }
        }
        Ok(out)
    }
    /// `typeProto(abbreviationOnly = true)` of a typealias's right-hand side: aliases stay
    /// aliases, at every level.
    fn ty_abbreviation_only(&mut self, t: TypeId) -> Result<p::Type, String> {
        let TypeKind::Class { class, args, nullable } = t.kind() else { return self.ty(t) };
        let alias = self.classes.is_some_and(|(r, session)| is_alias(r, session, t));
        let name = self.writer.class_name(class.as_string());
        let mut out = if alias {
            p::Type { type_alias_name: Some(name), ..Default::default() }
        } else {
            p::Type { class_name: Some(name), ..Default::default() }
        };
        for arg in args {
            out.argument.push(p::TypeArgument {
                projection: match arg {
                    Projection::Star => Some(p::Projection::Star),
                    Projection::In(_) => Some(p::Projection::In),
                    Projection::Out(_) => Some(p::Projection::Out),
                    _ => None,
                },
                type_: arg.type_or_none().map(|t| self.ty_abbreviation_only(t).map(Box::new)).transpose()?,
                ..Default::default()
            });
        }
        if *nullable {
            out.nullable = Some(true);
        }
        out.annotation = self.type_annotations(t)?;
        Ok(out)
    }
    /// `getAnnotations()`: retained type-use annotations, then compiler-defined attributes.
    fn type_annotations(&mut self, t: TypeId) -> Result<Vec<p::Annotation>, String> {
        let attrs = t.lower_bound_if_flexible().attrs();
        let mut out = Vec::new();
        let retained = |id: ClassId| {
            self.classes.and_then(|(r, session)| r.class_like(session, id)).is_some_and(|c| {
                !c.data().annotations.get().is_some_and(|a| {
                    a.iter().any(|v| {
                        v.class_id.as_string() == "kotlin/annotation/Retention"
                            && matches!(v.arguments.first(), Some((_, ConstValue::Enum(_, n))) if n.as_str() == "SOURCE")
                    })
                })
            })
        };
        let custom: Vec<ClassId> = attrs.annotations.iter().copied().filter(|&id| retained(id)).collect();
        for id in custom {
            out.push(p::Annotation { id: self.writer.class_name(id.as_string()), argument: Vec::new() });
        }
        if attrs.flags & ktrs_sema::types::attr_flags::EXTENSION_FUNCTION_TYPE != 0 {
            out.push(p::Annotation { id: self.writer.class_name("kotlin/ExtensionFunctionType"), argument: Vec::new() });
        }
        if attrs.context_function_type_params > 0 {
            let value = p::AnnotationValue {
                type_: Some(p::AnnotationValueType::Int),
                int_value: Some(i64::from(attrs.context_function_type_params)),
                ..Default::default()
            };
            out.push(p::Annotation {
                id: self.writer.class_name("kotlin/ContextFunctionTypeParams"),
                argument: vec![p::AnnotationArgument { name_id: self.string("count"), value }],
            });
        }
        if let Some(name) = attrs.parameter_name {
            let value = p::AnnotationValue {
                type_: Some(p::AnnotationValueType::String),
                string_value: Some(self.string(name.as_str())),
                ..Default::default()
            };
            out.push(p::Annotation {
                id: self.writer.class_name("kotlin/ParameterName"),
                argument: vec![p::AnnotationArgument { name_id: self.string("name"), value }],
            });
        }
        Ok(out)
    }
    fn type_argument(&mut self, arg: &Projection) -> Result<p::TypeArgument, String> {
        Ok(p::TypeArgument {
            projection: match arg {
                Projection::Star => Some(p::Projection::Star),
                Projection::In(_) => Some(p::Projection::In),
                Projection::Out(_) => Some(p::Projection::Out),
                _ => None,
            },
            type_: arg.type_or_none().map(|t| self.ty(t).map(Box::new)).transpose()?,
            ..Default::default()
        })
    }
    fn ty_unabbreviated(&mut self, t: TypeId) -> Result<p::Type, String> {
        let mut out = p::Type::default();
        match t.kind() {
            TypeKind::Class {
                class,
                args,
                nullable,
            } => {
                out.class_name = Some(self.writer.class_name(class.as_string()));
                if *nullable {
                    out.nullable = Some(true);
                }
                // fillFromPossiblyInnerType: an inner class keeps its own arguments and puts
                // the rest on `outerType`.
                let inner = self.classes.and_then(|(r, session)| r.class_like(session, *class)).filter(|c| {
                    c.data().status.get().is_some_and(|s| s.has(sf::INNER))
                });
                let (args, outer) = match inner {
                    Some(c) => {
                        let own = c
                            .data()
                            .type_parameters
                            .iter()
                            .filter(|t| t.data().owner.get() == Some(&ktrs_sema::symbols::TypeParamOwner::Class(c)))
                            .count()
                            .min(args.len());
                        let outer = class.outer().ok_or("inner class without outer")?;
                        (&args[..own], Some(TypeId::class(outer, args[own..].to_vec(), false)))
                    }
                    None => (&args[..], None),
                };
                for arg in args {
                    out.argument.push(p::TypeArgument {
                        projection: match arg {
                            Projection::Star => Some(p::Projection::Star),
                            Projection::In(_) => Some(p::Projection::In),
                            Projection::Out(_) => Some(p::Projection::Out),
                            _ => None,
                        },
                        type_: arg
                            .type_or_none()
                            .map(|t| self.ty(t).map(Box::new))
                            .transpose()?,
                        ..Default::default()
                    });
                }
                if let Some(outer) = outer {
                    out.outer_type = Some(Box::new(self.ty(outer)?));
                }
            }
            TypeKind::TypeParameter { param, nullable } => {
                if self.by_name.contains(param)
                    || matches!(
                        param.data().owner.get(),
                        Some(
                            ktrs_sema::symbols::TypeParamOwner::Callable(_)
                                | ktrs_sema::symbols::TypeParamOwner::TypeAlias(_)
                        )
                    )
                {
                    out.type_parameter_name = Some(self.string(param.name().as_str()));
                } else {
                    out.type_parameter = Some(
                        self.params
                            .iter()
                            .position(|p| p == param)
                            .ok_or("unregistered type parameter in metadata")?
                            as i32,
                    );
                }
                if *nullable {
                    out.nullable = Some(true);
                }
            }
            TypeKind::Flexible { lower, upper } => {
                out = self.ty(*lower)?;
                out.flexible_type_capabilities_id = Some(self.string("kotlin.jvm.PlatformType"));
                out.flexible_upper_bound = Some(Box::new(self.ty(*upper)?));
            }
            TypeKind::DefinitelyNotNull { original } => {
                out = self.ty(*original)?;
                out.flags = Some(2);
            }
            TypeKind::IntegerLiteral { .. } => {
                out.class_name = Some(self.writer.class_name("kotlin/Int"));
            }
            _ => return Err(format!("unsupported inferred metadata type: {t:?}")),
        }
        Ok(out)
    }
    /// Class parameters are registered and keep their class-wide id; a callable's or
    /// typealias's own parameters continue after the class's (a child serializer's interner).
    fn parameters(&mut self, params: &[TypeParamId]) -> Result<Vec<p::TypeParameter>, String> {
        params
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let d = id.data();
                Ok(p::TypeParameter {
                    id: self.params.iter().position(|p| *p == id).unwrap_or(self.params.len() + i) as i32,
                    name: self.string(d.name.as_str()),
                    reified: d.is_reified.then_some(true),
                    variance: match d.variance {ktrs_sema::types::Variance::In=>Some(p::Variance::In),ktrs_sema::types::Variance::Out=>Some(p::Variance::Out),_=>None},
                    upper_bound: id
                        .bounds()
                        .iter()
                        .filter(|&&t|!matches!(t.kind(),TypeKind::Class{class,nullable:true,..} if class.as_string()=="kotlin/Any"))
                        .map(|&t| self.ty(t))
                        .collect::<Result<_, _>>()?,
                    ..Default::default()
                })
            })
            .collect()
    }
    fn values(&mut self, params: &[ValueParam]) -> Result<Vec<p::ValueParameter>, String> {
        params
            .iter()
            .map(|v| {
                Ok(p::ValueParameter {
                    name: self.string(v.name.as_str()),
                    flags: nondefault(
                        if v.has_default { 2 } else { 0 }
                            | if v.is_crossinline { 4 } else { 0 }
                            | if v.is_noinline { 8 } else { 0 },
                        0,
                    ),
                    type_: Some(self.ty(v.ty)?),
                    vararg_element_type: v.vararg_element.map(|t| self.ty(t)).transpose()?,
                    ..Default::default()
                })
            })
            .collect()
    }
    /// `AnnotationSerializer.serializeAnnotation`.
    fn annotation(&mut self, v: &ktrs_sema::symbols::AnnotationValue) -> Result<p::Annotation, String> {
        let id = self.writer.class_name(v.class_id.as_string());
        let mut argument = Vec::new();
        for (name, value) in &v.arguments {
            argument.push(p::AnnotationArgument { name_id: self.string(name.as_str()), value: self.annotation_value(value)? });
        }
        // Vararg parameters without arguments are written as empty arrays.
        let parameters = self
            .classes
            .and_then(|(r, session)| r.class_like(session, v.class_id))
            .and_then(crate::java::facade::class_members)
            .and_then(|m| m.constructors.first().copied())
            .and_then(|ctor| ctor.data().signature.get())
            .map(|sig| sig.value_parameters.to_vec())
            .unwrap_or_default();
        for parameter in parameters {
            if parameter.vararg_element.is_some() && !v.arguments.iter().any(|(n, _)| *n == parameter.name) {
                let value = p::AnnotationValue { type_: Some(p::AnnotationValueType::Array), ..Default::default() };
                argument.push(p::AnnotationArgument { name_id: self.string(parameter.name.as_str()), value });
            }
        }
        Ok(p::Annotation { id, argument })
    }
    fn annotation_value(&mut self, v: &ConstValue) -> Result<p::AnnotationValue, String> {
        use p::AnnotationValueType as T;
        let mut out = p::AnnotationValue::default();
        let (ty, unsigned) = match v {
            ConstValue::Bool(b) => { out.int_value = Some(i64::from(*b)); (T::Boolean, false) }
            ConstValue::Char(c) => { out.int_value = Some(i64::from(*c)); (T::Char, false) }
            ConstValue::Byte(x) => { out.int_value = Some(i64::from(*x)); (T::Byte, false) }
            ConstValue::Short(x) => { out.int_value = Some(i64::from(*x)); (T::Short, false) }
            ConstValue::Int(x) => { out.int_value = Some(i64::from(*x)); (T::Int, false) }
            ConstValue::Long(x) => { out.int_value = Some(*x); (T::Long, false) }
            ConstValue::UByte(x) => { out.int_value = Some(i64::from(*x as i8)); (T::Byte, true) }
            ConstValue::UShort(x) => { out.int_value = Some(i64::from(*x as i16)); (T::Short, true) }
            ConstValue::UInt(x) => { out.int_value = Some(i64::from(*x as i32)); (T::Int, true) }
            ConstValue::ULong(x) => { out.int_value = Some(*x as i64); (T::Long, true) }
            ConstValue::Float(x) => { out.float_value = Some(*x); (T::Float, false) }
            ConstValue::Double(x) => { out.double_value = Some(*x); (T::Double, false) }
            ConstValue::String(x) => { out.string_value = Some(self.string(x)); (T::String, false) }
            ConstValue::Enum(class, name) => {
                out.class_id = Some(self.writer.class_name(class.as_string()));
                out.enum_value_id = Some(self.string(name.as_str()));
                (T::Enum, false)
            }
            ConstValue::Class(t) => {
                // KClassValue: arrays of classes keep the element class and a dimension count.
                let mut t = *t;
                let mut dimensions = 0;
                while let TypeKind::Class { class, args, .. } = t.kind() {
                    if class.as_string() != "kotlin/Array" { break; }
                    let Some(element) = args.first().and_then(|a| a.type_or_none()) else { break };
                    t = element;
                    dimensions += 1;
                }
                let TypeKind::Class { class, .. } = t.kind() else {
                    return Err("class literal annotation argument is not a class".into());
                };
                out.class_id = Some(self.writer.class_name(class.as_string()));
                if dimensions > 0 { out.array_dimension_count = Some(dimensions); }
                (T::Class, false)
            }
            ConstValue::Annotation(a) => { out.annotation = Some(Box::new(self.annotation(a)?)); (T::Annotation, false) }
            ConstValue::Array(values) => {
                out.array_element = values.iter().map(|v| self.annotation_value(v)).collect::<Result<_, _>>()?;
                (T::Array, false)
            }
            ConstValue::Null => return Err("null annotation argument".into()),
        };
        out.type_ = Some(ty);
        if unsigned { out.flags = Some(mf::IS_UNSIGNED.to_flags(1)); }
        Ok(out)
    }
    fn method_sig(&mut self, name: &str, desc: &str) -> p::JvmMethodSignature {
        p::JvmMethodSignature {
            name: Some(self.string(name)),
            desc: Some(self.string(desc)),
        }
    }
    fn alias(&mut self, c: ClassSymbol) -> Result<p::TypeAlias, String> {
        let d = c.data();
        let expansion = *d
            .alias_expansion
            .get()
            .ok_or("typealias expansion missing")?;
        Ok(p::TypeAlias {
            name: self.string(c.class_id().short_name().as_str()),
            flags: nondefault(common(*d.status.get().ok_or("typealias status missing")?, false), 6),
            type_parameter: self.parameters(&d.type_parameters)?,
            underlying_type: Some(self.ty_abbreviation_only(expansion.attrs().abbreviation.unwrap_or(expansion))?),
            expanded_type: Some(self.ty(expansion)?),
            ..Default::default()
        })
    }
}
fn visibility(v: Visibility) -> u16 {
    match v {
        Visibility::Private | Visibility::PrivateToThis => a::PRIVATE,
        Visibility::Protected | Visibility::ProtectedAndPackage => a::PROTECTED,
        Visibility::PackagePrivate => 0,
        _ => a::PUBLIC,
    }
}
fn common(s: Status, annotations: bool) -> i32 {
    let vis = match s.visibility {
        Visibility::Internal => 0,
        Visibility::Private => 1,
        Visibility::Protected | Visibility::ProtectedAndPackage => 2,
        Visibility::Public => 3,
        Visibility::PrivateToThis => 4,
        Visibility::Local => 5,
        _ => 3,
    };
    let modality = match s.modality {
        Modality::Final => 0,
        Modality::Open => 1,
        Modality::Abstract => 2,
        Modality::Sealed => 3,
    };
    i32::from(annotations) | mf::VISIBILITY.to_flags(vis) | mf::MODALITY.to_flags(modality)
}
fn class_flags(s: Status, k: ClassKind) -> i32 {
    let kind = match k {
        ClassKind::Class => 0,
        ClassKind::Interface => 1,
        ClassKind::EnumClass => 2,
        ClassKind::EnumEntry => 3,
        ClassKind::AnnotationClass => 4,
        ClassKind::Object => {
            if s.has(sf::COMPANION) {
                6
            } else {
                5
            }
        }
    };
    let mut f = common(s, false) | mf::CLASS_KIND.to_flags(kind);
    for (flag, field) in [
        (sf::INNER, mf::IS_INNER),
        (sf::DATA, mf::IS_DATA),
        (sf::VALUE_CLASS, mf::IS_VALUE_CLASS),
        (sf::FUN_INTERFACE, mf::IS_FUN_INTERFACE),
        (sf::HAS_ENUM_ENTRIES, mf::HAS_ENUM_ENTRIES),
    ] {
        if s.has(flag) {
            f |= field.to_flags(1);
        }
    }
    f
}
/// `ReturnValueStatus` (inherited by overrides in the STATUS phase).
fn return_value_status(s: Status) -> i32 {
    if s.has(sf::RETURN_VALUE_MUST_USE) {
        1
    } else if s.has(sf::RETURN_VALUE_IGNORABLE) {
        2
    } else {
        0
    }
}
fn function_flags(s: Status) -> i32 {
    let mut f = common(s, false) | mf::RETURN_VALUE_STATUS_FUNCTION.to_flags(return_value_status(s));
    for (flag, field) in [
        (sf::INLINE, mf::IS_INLINE),
        (sf::SUSPEND, mf::IS_SUSPEND),
        (sf::OPERATOR, mf::IS_OPERATOR),
        (sf::INFIX, mf::IS_INFIX),
        (sf::TAILREC, mf::IS_TAILREC),
        (sf::EXTERNAL, mf::IS_EXTERNAL_FUNCTION),
    ] {
        if s.has(flag) {
            f |= field.to_flags(1);
        }
    }
    f
}
fn property_flags(s: Status) -> i32 {
    let mut f = common(s, false) | mf::HAS_GETTER.to_flags(1) | mf::RETURN_VALUE_STATUS_PROPERTY.to_flags(return_value_status(s));
    for (flag, field) in [
        (sf::IS_VAR, mf::IS_VAR),
        (sf::IS_VAR, mf::HAS_SETTER),
        (sf::CONST, mf::IS_CONST),
        (sf::CONST, mf::HAS_CONSTANT),
        (sf::LATEINIT, mf::IS_LATEINIT),
        (sf::DELEGATED, mf::IS_DELEGATED),
    ] {
        if s.has(flag) {
            f |= field.to_flags(1);
        }
    }
    f
}
fn internal(c: ClassId) -> String {
    let raw = c.as_string();
    match raw.rsplit_once('/') {
        Some((pkg, rel)) => format!("{pkg}/{}", rel.replace('.', "$")),
        None => raw.replace('.', "$"),
    }
}
fn is_alias(r: &crate::session::Resolver, session: SessionId, t: TypeId) -> bool {
    matches!(t.kind(), TypeKind::Class { class, .. }
        if r.class_like(session, *class).is_some_and(|c| c.data().like == ClassLikeKind::TypeAlias))
}
/// Expands type aliases everywhere in `t` (JVM descriptors and signatures see expansions).
fn expand_aliases(r: &crate::session::Resolver, session: SessionId, t: TypeId) -> TypeId {
    match t.kind() {
        TypeKind::Class { .. } if is_alias(r, session, t) => {
            expand_aliases(r, session, r.fully_expanded_type(session, t, &|a| r.alias_expansion(a)))
        }
        TypeKind::Class { class, args, nullable } => {
            let expanded: Vec<Projection> = args
                .iter()
                .map(|p| match *p {
                    Projection::Star => Projection::Star,
                    Projection::Invariant(x) => Projection::Invariant(expand_aliases(r, session, x)),
                    Projection::In(x) => Projection::In(expand_aliases(r, session, x)),
                    Projection::Out(x) => Projection::Out(expand_aliases(r, session, x)),
                    Projection::Conflicting(x) => Projection::Conflicting(expand_aliases(r, session, x)),
                })
                .collect();
            if expanded.as_slice() == &args[..] {
                t
            } else {
                TypeId::class_with_attrs(*class, expanded, *nullable, t.attrs().clone())
            }
        }
        TypeKind::Flexible { lower, upper } => TypeId::flexible(expand_aliases(r, session, *lower), expand_aliases(r, session, *upper)),
        _ => t,
    }
}
/// `suspendFunctionTypeToFunctionTypeWithContinuation`: `suspend (P) -> R` is
/// `Function2<P, Continuation<R>, Any?>` at runtime.
fn suspend_function_as_plain(t: TypeId) -> Option<TypeId> {
    let TypeKind::Class { class, args, nullable } = t.kind() else { return None };
    let s = class.as_string();
    let n: usize = s.strip_prefix("kotlin/coroutines/SuspendFunction")?.parse().ok()?;
    let ret = args.last()?.type_or_none()?;
    let continuation = TypeId::class(
        ClassId::from_string("kotlin/coroutines/Continuation"),
        vec![Projection::Invariant(ret)],
        false,
    );
    let any = TypeId::class(ClassId::from_string("kotlin/Any"), ktrs_sema::types::Args::new(), true);
    let mut plain: Vec<Projection> = args[..args.len() - 1].to_vec();
    plain.push(Projection::Invariant(continuation));
    plain.push(Projection::Invariant(any));
    Some(TypeId::class_with_attrs(ClassId::from_string(&format!("kotlin/Function{}", n + 1)), plain, *nullable, t.attrs().clone()))
}
fn mapped(c: ClassId) -> String {
    let s = c.as_string();
    match s.as_str() {
        "kotlin/Any" => "java/lang/Object",
        "kotlin/Nothing" => "java/lang/Void",
        "kotlin/String" => "java/lang/String",
        "kotlin/CharSequence" => "java/lang/CharSequence",
        "kotlin/Number" => "java/lang/Number",
        "kotlin/Throwable" => "java/lang/Throwable",
        "kotlin/Comparable" => "java/lang/Comparable",
        "kotlin/Enum" => "java/lang/Enum",
        "kotlin/Annotation" => "java/lang/annotation/Annotation",
        "kotlin/collections/Iterable" | "kotlin/collections/MutableIterable" => {
            "java/lang/Iterable"
        }
        "kotlin/collections/Collection" | "kotlin/collections/MutableCollection" => {
            "java/util/Collection"
        }
        "kotlin/collections/List" | "kotlin/collections/MutableList" => "java/util/List",
        "kotlin/collections/Set" | "kotlin/collections/MutableSet" => "java/util/Set",
        "kotlin/collections/Map" | "kotlin/collections/MutableMap" => "java/util/Map",
        "kotlin/collections/Map.Entry" | "kotlin/collections/MutableMap.MutableEntry" => {
            "java/util/Map$Entry"
        }
        "kotlin/collections/Iterator" | "kotlin/collections/MutableIterator" => {
            "java/util/Iterator"
        }
        "kotlin/collections/ListIterator" | "kotlin/collections/MutableListIterator" => {
            "java/util/ListIterator"
        }
        _ => {
            if let Some(n) = s.strip_prefix("kotlin/coroutines/SuspendFunction").and_then(|n| n.parse::<usize>().ok()) {
                return format!("kotlin/jvm/functions/Function{}", n + 1);
            }
            if let Some(n) = s.strip_prefix("kotlin/Function") {
                return format!("kotlin/jvm/functions/Function{n}");
            }
            return internal(c);
        }
    }
    .to_string()
}
fn primitive(s: &str) -> Option<(&'static str, &'static str)> {
    Some(match s {
        "kotlin/Boolean" => ("Z", "java/lang/Boolean"),
        "kotlin/Byte" => ("B", "java/lang/Byte"),
        "kotlin/Char" => ("C", "java/lang/Character"),
        "kotlin/Short" => ("S", "java/lang/Short"),
        "kotlin/Int" => ("I", "java/lang/Integer"),
        "kotlin/Long" => ("J", "java/lang/Long"),
        "kotlin/Float" => ("F", "java/lang/Float"),
        "kotlin/Double" => ("D", "java/lang/Double"),
        _ => return None,
    })
}
fn descriptor(t: TypeId, boxed: bool, return_: bool) -> Result<String, String> {
    match t.kind() {
        TypeKind::Class {
            class,
            args,
            nullable,
        } => {
            let s = class.as_string();
            if return_ && s == "kotlin/Unit" && !*nullable {
                return Ok("V".into());
            }
            if let Some((p, b)) = primitive(&s) {
                return Ok(if boxed || *nullable {
                    format!("L{b};")
                } else {
                    p.into()
                });
            }
            if s == "kotlin/Array" {
                let element = args.first().and_then(|a| a.type_or_none());
                return Ok(format!(
                    "[{}",
                    element
                        .map(|t| descriptor(t, true, false))
                        .transpose()?
                        .unwrap_or("Ljava/lang/Object;".into())
                ));
            }
            if let Some(base) = s.strip_suffix("Array") {
                if let Some((p, _)) = primitive(base) {
                    return Ok(format!("[{p}"));
                }
            }
            Ok(format!("L{};", mapped(*class)))
        }
        TypeKind::TypeParameter { param, .. } => {
            let bound = param
                .bounds()
                .first()
                .copied()
                .ok_or("type parameter has no upper bound")?;
            descriptor(bound, true, false)
        }
        TypeKind::Flexible { lower, .. } => descriptor(*lower, boxed, return_),
        TypeKind::DefinitelyNotNull { original } => descriptor(*original, boxed, return_),
        TypeKind::IntegerLiteral { .. } => Ok("I".into()),
        _ => Err(format!("unsupported JVM type: {t:?}")),
    }
}
/// `FirJvmSignatureSerializer.requiresFunctionSignature`: whether `desc` differs from the
/// descriptor a reader rebuilds from class ids alone (type parameters/flexible types: always).
fn requires_function_signature(
    receiver: Option<TypeId>,
    params: &[ValueParam],
    ret: TypeId,
    desc: &str,
) -> bool {
    let default = |t: TypeId| match t.lower_bound_if_flexible().kind() {
        TypeKind::Class { class, .. } => Some(crate::library::jvm_names::map_class(&class.as_string())),
        _ => None,
    };
    let mut sb = String::from("(");
    for t in receiver.into_iter().chain(params.iter().map(|p| p.ty)) {
        let Some(d) = default(t) else { return true };
        sb.push_str(&d);
    }
    sb.push(')');
    let Some(d) = default(ret) else { return true };
    sb.push_str(&d);
    sb != desc
}
/// End (exclusive) of the leading `<...>` of a generic signature, nesting-aware.
fn generic_params_end(sig: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, ch) in sig.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}
/// The no-arg plugin's constructor: public `()V`, `@Deprecated(HIDDEN)` for Kotlin callers.
fn no_arg_constructor(writer: &mut ClassWriter, cp: &mut p::Class, meta: &mut Meta) -> Result<(), String> {
    const MESSAGE: &str = "No-arg constructor is hidden from direct usage";
    let mut method = MethodWriter::new("<init>", "()V", a::PUBLIC);
    method.deprecated = true;
    method.annotations.visible.push(Annotation {
        type_descriptor: "Lkotlin/Deprecated;".into(),
        elements: vec![
            ("message".into(), ElementValue::String(MESSAGE.into())),
            ("level".into(), ElementValue::Enum { type_descriptor: "Lkotlin/DeprecationLevel;".into(), const_name: "HIDDEN".into() }),
        ],
    });
    method.annotations.visible.push(Annotation { type_descriptor: "Ljava/lang/Deprecated;".into(), elements: Vec::new() });
    writer.methods.push(method);
    let deprecated = ktrs_sema::symbols::AnnotationValue {
        class_id: ClassId::from_string("kotlin/Deprecated"),
        arguments: [
            (ktrs_sema::name::Name::new("message"), ConstValue::String(MESSAGE.into())),
            (
                ktrs_sema::name::Name::new("level"),
                ConstValue::Enum(ClassId::from_string("kotlin/DeprecationLevel"), ktrs_sema::name::Name::new("HIDDEN")),
            ),
        ]
        .into_iter()
        .collect(),
    };
    let java_deprecated = ktrs_sema::symbols::AnnotationValue {
        class_id: ClassId::from_string("java/lang/Deprecated"),
        arguments: Default::default(),
    };
    let annotation = vec![meta.annotation(&deprecated)?, meta.annotation(&java_deprecated)?];
    cp.constructor.push(p::Constructor {
        flags: Some(mf::HAS_ANNOTATIONS.to_flags(1) | mf::VISIBILITY.to_flags(3) | mf::IS_SECONDARY.to_flags(1)),
        jvm_constructor_signature: Some(meta.method_sig("<init>", "()V")),
        annotation,
        ..Default::default()
    });
    Ok(())
}
fn not_null() -> Annotation<'static> {
    Annotation { type_descriptor: "Lorg/jetbrains/annotations/NotNull;".into(), elements: Vec::new() }
}
fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), c.as_str()),
        None => String::new(),
    }
}
fn has_annotation(as_: &[ktrs_sema::symbols::AnnotationValue], name: &str) -> bool {
    as_.iter().any(|a| a.class_id.as_string() == name)
}
fn annotation_string(as_: &[ktrs_sema::symbols::AnnotationValue], name: &str) -> Option<String> {
    as_.iter()
        .find(|a| a.class_id.as_string() == name)
        .and_then(|a| a.arguments.first())
        .and_then(|(_, v)| match v {
            ConstValue::String(s) => Some(s.to_string()),
            _ => None,
        })
}
/// An inline class type as a plain non-generic reference of the same nullability, for its
/// nullability annotation.
fn inline_class_reference(t: TypeId) -> TypeId {
    TypeId::class(ClassId::from_string("kotlin/Any"), ktrs_sema::types::Args::new(), t.lower_bound_if_flexible().is_marked_nullable())
}
fn nullable_annotation(as_: &mut Annotations<'static>, t: TypeId) {
    // Platform (flexible) types have unknown nullability: no annotation.
    if matches!(t.kind(), TypeKind::Flexible { .. }) {
        return;
    }
    if matches!(t.kind(),TypeKind::TypeParameter{param,nullable:false} if param.bounds().iter().any(|b|b.is_marked_nullable()))
    {
        return;
    }

    if descriptor(t, false, false).is_ok_and(|d| d.starts_with('L') || d.starts_with('[')) {
        as_.invisible.push(Annotation {
            type_descriptor: if t.is_marked_nullable() {
                "Lorg/jetbrains/annotations/Nullable;"
            } else {
                "Lorg/jetbrains/annotations/NotNull;"
            }
            .into(),
            elements: Vec::new(),
        });
    }
}
fn constant(c: &ConstValue) -> Result<Constant<'static>, String> {
    Ok(match c {
        ConstValue::Bool(v) => Constant::Integer(i32::from(*v)),
        ConstValue::Char(v) => Constant::Integer(i32::from(*v)),
        ConstValue::Byte(v) => Constant::Integer(i32::from(*v)),
        ConstValue::Short(v) => Constant::Integer(i32::from(*v)),
        ConstValue::Int(v) => Constant::Integer(*v),
        ConstValue::Long(v) => Constant::Long(*v),
        ConstValue::Float(v) => Constant::Float(*v),
        ConstValue::Double(v) => Constant::Double(*v),
        ConstValue::String(v) => Constant::String(Cow::Owned(v.to_string())),
        _ => return Err("unsupported JVM ConstantValue".into()),
    })
}
fn nondefault(value: i32, default: i32) -> Option<i32> {
    (value != default).then_some(value)
}

fn file_has_annotation(file: &HirFile, name: &str) -> bool {
    file.file_annotations.iter().any(|&id|matches!(&file.expr(id).kind,ktrs_sema::hir::ExprKind::AnnotationCall{callee,..} if callee.as_str()==name))
}
fn file_annotation_string(file: &HirFile, name: &str) -> Result<Option<String>, String> {
    for &id in &file.file_annotations {
        if let ktrs_sema::hir::ExprKind::AnnotationCall {
            callee,
            arguments,
            arguments_body,
            ..
        } = &file.expr(id).kind
        {
            if callee.as_str() == name {
                let arg = arguments
                    .first()
                    .ok_or("JvmName requires a string argument")?;
                if let ktrs_sema::hir::ExprKind::Literal {
                    value: ktrs_sema::hir::LiteralValue::String(s),
                    ..
                } = &file.body(*arguments_body).expr(arg.expr).kind
                {
                    return Ok(Some(s.to_string()));
                }
                return Err("JvmName constant expression must be resolved before emission".into());
            }
        }
    }
    Ok(None)
}
