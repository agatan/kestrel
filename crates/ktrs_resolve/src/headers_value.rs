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

use super::{class_flags, descriptor, nullable_annotation, visibility, Emitter, Meta};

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
    if !class.data().type_parameters.is_empty() {
        return Err(unsupported());
    }
    let DeclKind::Class(source) = &emitter.file.decl(declaration).kind else {
        return Err("value class owner is not a class declaration".into());
    };
    let mut constructor = None;
    let mut property = None;
    for &member in &source.declarations {
        match emitter.symbols.get(member) {
            Some(DeclSymbol::Callable(callable)) => match callable.kind() {
                CallableKind::Constructor if constructor.is_none() => constructor = Some(callable),
                CallableKind::Property if property.is_none() => property = Some(callable),
                _ => return Err(unsupported()),
            },
            Some(DeclSymbol::Class(_)) => return Err(unsupported()),
            Some(DeclSymbol::TypeParameter(_)) => return Err(unsupported()),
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
    if underlying
        .class_id()
        .and_then(|id| emitter.phase.r.class_like(emitter.session, id))
        .is_some_and(|s| {
            s.data()
                .status
                .get()
                .is_some_and(|status| status.has(ktrs_sema::symbols::status_flags::VALUE_CLASS))
        })
    {
        return Err(format!(
            "nested value-class representation is not implemented: {}",
            class.class_id()
        ));
    }
    let underlying_descriptor = descriptor(underlying, false, false)?;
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
    let mut meta = Meta::default();
    let mut cp = p::Class {
        flags: Some(class_flags(status, ClassKind::Class) | mf::HAS_ANNOTATIONS.to_flags(1)),
        fq_name: meta.writer.class_name(class.class_id().as_string()),
        ..Default::default()
    };
    for &ty in class
        .data()
        .supertypes
        .get()
        .ok_or("value class supertypes missing")?
        .iter()
    {
        cp.supertype.push(meta.ty(ty)?);
    }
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
    writer.fields.clear();
    writer.methods.clear();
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
    nullable_annotation(&mut constructor_impl.annotations, underlying);
    let mut parameter_annotations = ktrs_jvm::classfile::Annotations::default();
    nullable_annotation(&mut parameter_annotations, underlying);
    constructor_impl
        .invisible_parameter_annotations
        .push(parameter_annotations.invisible);
    writer.methods.push(constructor_impl);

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
        writer
            .methods
            .push(MethodWriter::new(name, instance_descriptor, a::PUBLIC));
        writer.methods.push(MethodWriter::new(
            &lowered_name,
            &lowered_descriptor,
            a::PUBLIC | a::STATIC,
        ));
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
