//! JVM representation of a single-field value class. Arbitrary member-name mangling and
//! secondary constructors require a separate lowering; reject them before producing output.
use ktrs_jvm::classfile::access as a;
use ktrs_jvm::classfile::writer::{ClassWriter, MethodWriter};
use ktrs_jvm::metadata::{flags as mf, proto as p};
use ktrs_sema::hir::{ClassKind, DeclId, DeclKind};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableKind, ClassSymbol, ValueParam};
use ktrs_sema::types::{Args, TypeId};

use crate::source_provider::DeclSymbol;

use super::{class_flags, descriptor, visibility, Emitter, Meta};

pub(super) fn lower(
    emitter: &Emitter<'_>,
    class: ClassSymbol,
    declaration: DeclId,
    writer: &mut ClassWriter,
    class_proto: &mut p::Class,
    metadata: &mut Meta,
) -> Result<(), String> {
    let unsupported = || {
        format!(
            "value class {} requires unsupported member mangling or constructors",
            class.class_id()
        )
    };
    let DeclKind::Class(source) = &emitter.file.decl(declaration).kind else {
        return Err("value class owner is not a class declaration".into());
    };
    let mut constructor = None;
    let mut secondary = Vec::new();
    let mut property = None;
    let mut members = Vec::new();
    let mut nested = Vec::new();
    for &member in &source.declarations {
        match emitter.symbols.get(member) {
            Some(DeclSymbol::Callable(callable)) => match callable.kind() {
                CallableKind::Constructor
                    if matches!(&emitter.file.decl(member).kind, DeclKind::Constructor(c) if c.is_primary) =>
                {
                    constructor = Some(callable)
                }
                CallableKind::Constructor => secondary.push(callable),
                CallableKind::Property if property.is_none() => property = Some(callable),
                CallableKind::Function | CallableKind::Property => members.push(callable),
                _ => return Err(unsupported()),
            },
            // Nested classes (the companion) were emitted by the caller; their metadata
            // entries and hoisted fields are kept below.
            Some(DeclSymbol::Class(c)) => nested.push(c),
            Some(DeclSymbol::TypeParameter(_)) => {}
            None => {}
        }
    }
    let constructor = constructor.ok_or_else(unsupported)?;
    let property = property.ok_or_else(unsupported)?;
    let parameters = &constructor
        .data()
        .signature
        .get()
        .ok_or("value constructor signature missing")?
        .value_parameters;
    if parameters.len() != 1 || parameters[0].has_default || parameters[0].name != property.name() {
        return Err(unsupported());
    }
    let underlying = crate::body::implicit::return_type(emitter.phase, property);
    // A value class over a value class is represented by the innermost underlying type.
    let underlying_descriptor = descriptor(emitter.jvm_top(underlying), false, false)?;
    let class_descriptor = format!("L{};", writer.name);
    let status = *class
        .data()
        .status
        .get()
        .ok_or("value class status missing")?;
    let constructor_status = *constructor
        .data()
        .status
        .get()
        .ok_or("value constructor status missing")?;
    let mut meta = Meta::new(emitter.phase.r, emitter.session);
    meta.register(&class.data().type_parameters);
    let mut cp = p::Class {
        flags: Some(class_flags(status, ClassKind::Class) | mf::HAS_ANNOTATIONS.to_flags(1)),
        fq_name: meta.writer.class_name(class.class_id().as_string()),
        ..Default::default()
    };
    meta.by_name = class.data().type_parameters.to_vec();
    cp.type_parameter = meta.parameters(&class.data().type_parameters)?;
    for &ty in class
        .data()
        .supertypes
        .get()
        .ok_or("value class supertypes missing")?
        .iter()
    {
        cp.supertype.push(meta.ty(ty)?);
    }
    meta.by_name.clear();
    let values = meta.values(parameters)?;
    let constructor_descriptor = format!("({underlying_descriptor}){underlying_descriptor}");
    cp.constructor.push(p::Constructor {
        flags: super::nondefault(super::common(constructor_status, false) & 15, 6),
        value_parameter: values,
        jvm_constructor_signature: Some(
            meta.method_sig("constructor-impl", &constructor_descriptor),
        ),
        ..Default::default()
    });
    let secondary_impls = secondary_constructors(emitter, &underlying_descriptor, &secondary, &mut cp, &mut meta)?;
    // Keep what the caller produced for nested classes: the companion instance field,
    // hoisted companion property fields and their `$cp` accessors.
    let kept_fields: Vec<_> = writer.fields.drain(..).filter(|f| f.access_flags & a::STATIC != 0).collect();
    let kept_methods: Vec<_> =
        writer.methods.drain(..).filter(|m| m.name.starts_with("access$") && m.name.ends_with("$cp")).collect();
    writer.fields.extend(kept_fields);
    writer.methods.extend(kept_methods);
    for c in &nested {
        let status = c.data().status.get().ok_or("nested status missing")?;
        if matches!(status.visibility, ktrs_sema::hir::Visibility::Private | ktrs_sema::hir::Visibility::PrivateToThis) {
            continue;
        }
        cp.nested_class_name.push(meta.string(c.class_id().short_name().as_str()));
        meta.order.push(super::Slot::NestedClass(cp.nested_class_name.len() - 1));
    }
    if let Some(name) = class.data().companion_name() {
        cp.companion_object_name = Some(meta.string(name.as_str()));
    }
    emitter.callable(
        writer,
        &mut meta,
        &mut cp.function,
        &mut cp.property,
        property,
        false,
        false,
    )?;

    let mut physical_constructor = MethodWriter::new(
        "<init>",
        format!("({underlying_descriptor})V"),
        a::PRIVATE | a::SYNTHETIC,
    );
    physical_constructor.parameter_annotations.clear();
    physical_constructor.invisible_parameter_annotations.clear();
    writer.methods.push(physical_constructor);
    let mut constructor_impl = MethodWriter::new(
        "constructor-impl",
        &constructor_descriptor,
        visibility(constructor_status.visibility) | a::STATIC,
    );
    // constructor-impl returns the (non-null) value class itself, unboxed.
    emitter.nullable_annotation(&mut constructor_impl.annotations, crate::member_scopes::default_type(class));
    if !class.data().type_parameters.is_empty() {
        let ret = emitter.type_signature(underlying, super::Mode::Return)?;
        let ret = if ret.starts_with('T') { "Ljava/lang/Object;".to_string() } else { ret };
        constructor_impl.signature = Some(format!(
            "{}({}){ret}",
            emitter.type_parameters_signature(&class.data().type_parameters)?,
            emitter.type_signature(underlying, super::Mode::Parameter)?,
        ));
    }
    let mut parameter_annotations = ktrs_jvm::classfile::Annotations::default();
    emitter.nullable_annotation(&mut parameter_annotations, underlying);
    constructor_impl
        .invisible_parameter_annotations
        .push(parameter_annotations.invisible);
    writer.methods.push(constructor_impl);
    writer.methods.extend(secondary_impls);

    let declared_any_members = members_static_forms(emitter, &underlying_descriptor, &members, writer, &mut cp, &mut meta)?;
    let primitive = |name: &str| TypeId::class(ClassId::from_string(name), Args::new(), false);
    for (name, suffix, return_type, has_other) in [
        ("equals", "Z", primitive("kotlin/Boolean"), true),
        ("hashCode", "I", primitive("kotlin/Int"), false),
        (
            "toString",
            "Ljava/lang/String;",
            primitive("kotlin/String"),
            false,
        ),
    ] {
        let instance_descriptor = if has_other {
            format!("(Ljava/lang/Object;){suffix}")
        } else {
            format!("(){suffix}")
        };
        let lowered_descriptor = if has_other {
            format!("({underlying_descriptor}Ljava/lang/Object;){suffix}")
        } else {
            format!("({underlying_descriptor}){suffix}")
        };
        let lowered_name = format!("{name}-impl");
        let mut instance = MethodWriter::new(name, instance_descriptor, a::PUBLIC);
        let mut lowered = MethodWriter::new(&lowered_name, &lowered_descriptor, a::PUBLIC | a::STATIC);
        // A declared toString carries its declaration's @NotNull.
        if name == "toString" && declared_any_members.contains(&name) {
            instance.annotations.invisible.push(super::not_null());
            lowered.annotations.invisible.push(super::not_null());
        }
        writer.methods.push(instance);
        writer.methods.push(lowered);
        if declared_any_members.contains(&name) {
            continue; // its metadata came from the declaration
        }
        let function_name = meta.string(name);
        let result = meta.ty(return_type)?;
        let parameters = if has_other {
            meta.values(&[ValueParam {
                name: Name::new("other"),
                ty: TypeId::class(ClassId::from_string("kotlin/Any"), Args::new(), true),
                vararg_element: None,
                has_default: false,
                is_crossinline: false,
                is_noinline: false,
                symbol: None,
            }])?
        } else {
            Vec::new()
        };
        cp.function.push(p::Function {
            name: function_name,
            flags: Some(
                214 | if has_other {
                    mf::IS_OPERATOR.to_flags(1)
                } else {
                    0
                } | mf::RETURN_VALUE_STATUS_FUNCTION.to_flags(1),
            ),
            return_type: Some(result),
            value_parameter: parameters,
            jvm_method_signature: Some(meta.method_sig(&lowered_name, &lowered_descriptor)),
            ..Default::default()
        });
        meta.late.push((
            super::Slot::Function(cp.function.len() - 1),
            super::MemberKey::function(name, false, usize::from(has_other), 0),
        ));
    }
    writer.methods.push(MethodWriter::new(
        "box-impl",
        format!("({underlying_descriptor}){class_descriptor}"),
        a::PUBLIC | a::STATIC | a::FINAL | a::SYNTHETIC,
    ));
    writer.methods.push(MethodWriter::new(
        "unbox-impl",
        format!("(){underlying_descriptor}"),
        a::PUBLIC | a::FINAL | a::SYNTHETIC,
    ));
    writer.methods.push(MethodWriter::new(
        "equals-impl0",
        format!("({underlying_descriptor}{underlying_descriptor})Z"),
        a::PUBLIC | a::STATIC | a::FINAL,
    ));
    cp.inline_class_underlying_property_name = Some(meta.string(property.name().as_str()));
    // A non-public underlying property: its type is not otherwise visible.
    let private_underlying = property.data().status.get().is_some_and(|s| {
        !matches!(s.visibility, ktrs_sema::hir::Visibility::Public | ktrs_sema::hir::Visibility::Protected)
    });
    if private_underlying {
        cp.inline_class_underlying_type = Some(meta.ty(underlying)?);
    }
    // The property's metadata already supplies the underlying type; kotlinc omits field18.
    if emitter.module != "main" {
        cp.jvm_class_module_name = Some(meta.string(emitter.module));
    }
    cp.annotation.push(p::Annotation {
        id: meta.writer.class_name("kotlin/jvm/JvmInline"),
        ..Default::default()
    });
    *metadata = meta;
    *class_proto = cp;
    Ok(())
}

/// Value class members compile to static methods taking the underlying value first, named
/// `<name>-impl` unless mangled; overrides keep an instance method too. Metadata records the
/// static method. Returns the names of declared Any members (toString/equals/hashCode), whose
/// JVM methods the caller generates.
fn members_static_forms(
    emitter: &Emitter<'_>,
    underlying: &str,
    members: &[ktrs_sema::symbols::CallableSymbol],
    writer: &mut ClassWriter,
    cp: &mut p::Class,
    meta: &mut Meta,
) -> Result<Vec<&'static str>, String> {
    let mut any_members = Vec::new();
    for &member in members {
        let mut scratch = ClassWriter::new(writer.name.clone());
        let (functions_before, properties_before) = (cp.function.len(), cp.property.len());
        emitter.callable(&mut scratch, meta, &mut cp.function, &mut cp.property, member, false, false)?;
        let status = *member.data().status.get().ok_or("member status missing")?;
        let is_override = status.has(ktrs_sema::symbols::status_flags::OVERRIDE);
        let any_member = match member.name().as_str() {
            "toString" | "hashCode" | "equals" if is_override && member.kind() == CallableKind::Function => {
                Some(match member.name().as_str() {
                    "toString" => "toString",
                    "hashCode" => "hashCode",
                    _ => "equals",
                })
            }
            _ => None,
        };
        let mut renamed = Vec::new();
        for m in scratch.methods {
            if m.access_flags & a::STATIC != 0 && m.name.ends_with("$default") {
                continue; // regenerated from the static form below
            }
            let static_name = if m.name.contains('-') { m.name.clone() } else { format!("{}-impl", m.name) };
            let static_descriptor = format!("({underlying}{}", &m.descriptor[1..]);
            renamed.push((m.name.clone(), m.descriptor.clone(), static_name.clone(), static_descriptor.clone()));
            if any_member.is_some() {
                continue;
            }
            let mut flags = (m.access_flags & !(a::ABSTRACT)) | a::STATIC;
            if is_override {
                flags &= !a::FINAL;
            } else {
                flags |= a::FINAL;
            }
            let mut lowered = MethodWriter::new(&static_name, &static_descriptor, flags);
            lowered.annotations = m.annotations.clone();
            if !m.invisible_parameter_annotations.is_empty() {
                lowered.invisible_parameter_annotations = std::iter::once(Vec::new()).chain(m.invisible_parameter_annotations.iter().cloned()).collect();
            }
            if !m.parameter_annotations.is_empty() {
                lowered.parameter_annotations = std::iter::once(Vec::new()).chain(m.parameter_annotations.iter().cloned()).collect();
            }
            if member.data().signature.get().is_some_and(|s| s.value_parameters.iter().any(|p| p.has_default)) && m.access_flags & a::SYNTHETIC == 0 {
                let split = static_descriptor.find(')').ok_or("invalid method descriptor")?;
                let count = member.data().signature.get().map_or(0, |s| s.value_parameters.len());
                let masks = "I".repeat(count.div_ceil(32));
                writer.methods.push(MethodWriter::new(
                    format!("{static_name}$default"),
                    format!("{}{masks}Ljava/lang/Object;){}", &static_descriptor[..split], &static_descriptor[split + 1..]),
                    a::PUBLIC | a::STATIC | a::SYNTHETIC,
                ));
            }
            writer.methods.push(lowered);
            if is_override {
                let mut instance = m;
                instance.access_flags &= !(a::FINAL | a::ABSTRACT);
                writer.methods.push(instance);
            }
        }
        if let Some(name) = any_member {
            any_members.push(name);
        }
        // Metadata points at the static methods.
        let rename = |meta: &mut Meta, sig: &mut Option<p::JvmMethodSignature>, jvm_name: &str, jvm_desc: &str| {
            if let Some((_, _, name, desc)) = renamed.iter().find(|(n, d, _, _)| n == jvm_name && d == jvm_desc) {
                *sig = Some(meta.method_sig(name, desc));
            }
        };
        for f in &mut cp.function[functions_before..] {
            let name = if any_member.is_some() { member.name().as_str().to_string() } else { emitter_jvm_name(meta, f) };
            let desc = renamed.iter().find(|(n, _, _, _)| *n == name).map(|(_, d, _, _)| d.clone()).unwrap_or_default();
            rename(meta, &mut f.jvm_method_signature, &name, &desc);
        }
        for prop in &mut cp.property[properties_before..] {
            if let Some(ps) = &mut prop.jvm_property_signature {
                for accessor in [&mut ps.getter, &mut ps.setter] {
                    let Some(sig) = accessor.as_ref() else { continue };
                    let (Some(n), Some(d)) = (sig.name, sig.desc) else { continue };
                    let (n, d) = (meta.writer.strings_entry(n), meta.writer.strings_entry(d));
                    rename(meta, accessor, &n, &d);
                }
            }
        }
    }
    Ok(any_members)
}

/// The JVM name a function proto was emitted under (its signature's name, or its own).
fn emitter_jvm_name(meta: &Meta, f: &p::Function) -> String {
    f.jvm_method_signature
        .as_ref()
        .and_then(|s| s.name)
        .map_or_else(|| meta.writer.strings_entry(f.name), |n| meta.writer.strings_entry(n))
}

/// Secondary constructors of a value class are static `constructor-impl` factories returning
/// the underlying value (`$default` with a DefaultConstructorMarker); private ones are dropped
/// by header mode, though metadata lists them.
fn secondary_constructors(
    emitter: &Emitter<'_>,
    underlying: &str,
    constructors: &[ktrs_sema::symbols::CallableSymbol],
    cp: &mut p::Class,
    meta: &mut Meta,
) -> Result<Vec<MethodWriter>, String> {
    let mut out = Vec::new();
    for &ctor in constructors {
        let status = *ctor.data().status.get().ok_or("constructor status missing")?;
        let (m, params) = emitter.method(ctor, false, false)?;
        let private = matches!(status.visibility, ktrs_sema::hir::Visibility::Private | ktrs_sema::hir::Visibility::PrivateToThis);
        let descriptor = format!("{}{underlying}", &m.descriptor[..m.descriptor.len() - 1]);
        let mut flags = super::common(status, false) & 15;
        flags |= mf::IS_SECONDARY.to_flags(1);
        let value_parameter = emitter.values(meta, &params)?;
        cp.constructor.push(p::Constructor {
            flags: super::nondefault(flags, 6),
            value_parameter,
            jvm_constructor_signature: (!private).then(|| meta.method_sig("constructor-impl", &descriptor)),
            ..Default::default()
        });
        if private {
            continue;
        }
        let mut factory = MethodWriter::new("constructor-impl", &descriptor, (m.access_flags & !(a::FINAL | a::VARARGS)) | a::STATIC);
        factory.invisible_parameter_annotations = m.invisible_parameter_annotations.clone();
        factory.parameter_annotations = m.parameter_annotations.clone();
        emitter.nullable_annotation(&mut factory.annotations, crate::member_scopes::default_type(
            ctor.data().dispatch_class.and_then(|id| emitter.phase.r.class_like(emitter.session, id)).ok_or("value class missing")?,
        ));
        if params.iter().any(|p| p.has_default) {
            let masks = "I".repeat(params.len().div_ceil(32));
            out.push(MethodWriter::new(
                "constructor-impl$default",
                format!("{}{masks}Lkotlin/jvm/internal/DefaultConstructorMarker;){underlying}", &m.descriptor[..m.descriptor.len() - 2]),
                (m.access_flags & !(a::FINAL | a::VARARGS)) | a::STATIC | a::SYNTHETIC,
            ));
        }
        out.push(factory);
    }
    Ok(out)
}
