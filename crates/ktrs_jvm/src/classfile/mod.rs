//! Class file parser (JVMS chapter 4), zero-copy over the input bytes.
//!
//! Attribute handling follows ASM (which kotlinc uses to read binary Java classes): attributes are
//! recognised by name regardless of class file version, a repeated attribute replaces the earlier
//! one, declared attribute lengths bound the parse but trailing bytes are tolerated, and unknown
//! attributes (including `Code` and `Module`) are kept as raw bytes without decoding.

mod annotations;
mod constant_pool;
mod reader;
pub mod signature;
pub mod writer;

use std::borrow::Cow;

pub use annotations::{
    Annotation, Annotations, ElementValue, LocalVarTargetEntry, TypeAnnotation,
    TypeAnnotationTarget, TypePathStep,
};
pub use constant_pool::{
    decode_modified_utf8, decode_modified_utf8_units, Constant, ConstantPool, CpEntry,
};

use annotations::{parse_element_value, parse_parameter_annotations};
use reader::Reader;

use crate::error::Result;

/// Access flags (JVMS tables 4.1-B, 4.5-A, 4.6-A, 4.7.6-A, 4.7.24-A).
pub mod access {
    pub const PUBLIC: u16 = 0x0001;
    pub const PRIVATE: u16 = 0x0002;
    pub const PROTECTED: u16 = 0x0004;
    pub const STATIC: u16 = 0x0008;
    pub const FINAL: u16 = 0x0010;
    /// Class: `ACC_SUPER`; method: `ACC_SYNCHRONIZED`.
    pub const SUPER: u16 = 0x0020;
    pub const SYNCHRONIZED: u16 = 0x0020;
    /// Field: `ACC_VOLATILE`; method: `ACC_BRIDGE`.
    pub const VOLATILE: u16 = 0x0040;
    pub const BRIDGE: u16 = 0x0040;
    /// Field: `ACC_TRANSIENT`; method: `ACC_VARARGS`.
    pub const TRANSIENT: u16 = 0x0080;
    pub const VARARGS: u16 = 0x0080;
    pub const NATIVE: u16 = 0x0100;
    pub const INTERFACE: u16 = 0x0200;
    pub const ABSTRACT: u16 = 0x0400;
    pub const STRICT: u16 = 0x0800;
    pub const SYNTHETIC: u16 = 0x1000;
    pub const ANNOTATION: u16 = 0x2000;
    pub const ENUM: u16 = 0x4000;
    /// Class: `ACC_MODULE`; parameter: `ACC_MANDATED`.
    pub const MODULE: u16 = 0x8000;
    pub const MANDATED: u16 = 0x8000;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawAttribute<'a> {
    pub name: Cow<'a, str>,
    pub data: &'a [u8],
}

#[derive(Clone, Debug, PartialEq)]
pub struct InnerClass<'a> {
    pub inner_class: Cow<'a, str>,
    pub outer_class: Option<Cow<'a, str>>,
    /// `None` for anonymous classes.
    pub inner_name: Option<Cow<'a, str>>,
    pub access_flags: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnclosingMethod<'a> {
    pub class: Cow<'a, str>,
    /// `(name, descriptor)`, absent when not enclosed by a method (e.g. initializers).
    pub method: Option<(Cow<'a, str>, Cow<'a, str>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MethodParameter<'a> {
    pub name: Option<Cow<'a, str>>,
    pub access_flags: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordComponent<'a> {
    pub name: Cow<'a, str>,
    pub descriptor: Cow<'a, str>,
    pub signature: Option<Cow<'a, str>>,
    pub annotations: Annotations<'a>,
    pub other_attributes: Vec<RawAttribute<'a>>,
}

/// `Module` attribute (JVMS 4.7.25).
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleAttribute<'a> {
    pub name: Cow<'a, str>,
    pub flags: u16,
    pub version: Option<Cow<'a, str>>,
    pub requires: Vec<ModuleRequires<'a>>,
    pub exports: Vec<ModuleExports<'a>>,
    pub opens: Vec<ModuleExports<'a>>,
    /// Service interfaces (internal names).
    pub uses: Vec<Cow<'a, str>>,
    /// `(service, implementations)`.
    pub provides: Vec<(Cow<'a, str>, Vec<Cow<'a, str>>)>,
}

/// Module flags (`requires_flags` / `exports_flags` / `module_flags`).
pub mod module_flags {
    pub const OPEN: u16 = 0x0020;
    pub const TRANSITIVE: u16 = 0x0020;
    pub const STATIC_PHASE: u16 = 0x0040;
    pub const SYNTHETIC: u16 = 0x1000;
    pub const MANDATED: u16 = 0x8000;
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModuleRequires<'a> {
    pub module: Cow<'a, str>,
    pub flags: u16,
    pub version: Option<Cow<'a, str>>,
}

/// An `exports` or `opens` entry; `to` empty means unqualified.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleExports<'a> {
    /// Internal form (`java/lang`).
    pub package: Cow<'a, str>,
    pub flags: u16,
    pub to: Vec<Cow<'a, str>>,
}

impl ModuleAttribute<'_> {
    /// Whether `package` is exported to `module` (`None`: to everyone, i.e. unqualified only).
    pub fn exports_package(&self, package: &str, to_module: Option<&str>) -> bool {
        self.exports.iter().any(|e| {
            e.package == package
                && (e.to.is_empty() || to_module.is_some_and(|m| e.to.iter().any(|t| t == m)))
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldInfo<'a> {
    pub access_flags: u16,
    pub name: Cow<'a, str>,
    pub descriptor: Cow<'a, str>,
    pub signature: Option<Cow<'a, str>>,
    pub constant_value: Option<Constant<'a>>,
    pub deprecated: bool,
    pub synthetic_attribute: bool,
    pub annotations: Annotations<'a>,
    pub other_attributes: Vec<RawAttribute<'a>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MethodInfo<'a> {
    pub access_flags: u16,
    pub name: Cow<'a, str>,
    pub descriptor: Cow<'a, str>,
    pub signature: Option<Cow<'a, str>>,
    pub exceptions: Vec<Cow<'a, str>>,
    /// `MethodParameters`; `None` when the attribute is absent.
    pub parameters: Option<Vec<MethodParameter<'a>>>,
    pub annotation_default: Option<ElementValue<'a>>,
    /// Indexed by the attribute's own parameter numbering, which javac does not always align
    /// with the descriptor (synthetic/mandated parameters); consumers must reconcile.
    pub visible_parameter_annotations: Option<Vec<Vec<Annotation<'a>>>>,
    pub invisible_parameter_annotations: Option<Vec<Vec<Annotation<'a>>>>,
    pub deprecated: bool,
    pub synthetic_attribute: bool,
    pub has_code: bool,
    pub annotations: Annotations<'a>,
    /// Includes `Code` (undecoded).
    pub other_attributes: Vec<RawAttribute<'a>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ClassFile<'a> {
    pub minor_version: u16,
    pub major_version: u16,
    pub constant_pool: ConstantPool<'a>,
    pub access_flags: u16,
    pub this_class: Cow<'a, str>,
    /// `None` only for `java/lang/Object` and `module-info`.
    pub super_class: Option<Cow<'a, str>>,
    pub interfaces: Vec<Cow<'a, str>>,
    pub fields: Vec<FieldInfo<'a>>,
    pub methods: Vec<MethodInfo<'a>>,
    pub signature: Option<Cow<'a, str>>,
    pub source_file: Option<Cow<'a, str>>,
    pub inner_classes: Vec<InnerClass<'a>>,
    pub enclosing_method: Option<EnclosingMethod<'a>>,
    pub nest_host: Option<Cow<'a, str>>,
    pub nest_members: Vec<Cow<'a, str>>,
    pub permitted_subclasses: Vec<Cow<'a, str>>,
    /// `Record` components; `None` when not a record.
    pub record_components: Option<Vec<RecordComponent<'a>>>,
    /// `Module` attribute of a `module-info` class.
    pub module: Option<ModuleAttribute<'a>>,
    /// `ModulePackages` attribute (internal-form package names).
    pub module_packages: Vec<Cow<'a, str>>,
    /// `ModuleMainClass` attribute.
    pub module_main_class: Option<Cow<'a, str>>,
    pub deprecated: bool,
    pub synthetic_attribute: bool,
    pub annotations: Annotations<'a>,
    /// Includes `BootstrapMethods`, `SourceDebugExtension`, ... undecoded.
    pub other_attributes: Vec<RawAttribute<'a>>,
}

impl<'a> ClassFile<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<ClassFile<'a>> {
        let mut r = Reader::new(bytes);
        if r.u4()? != 0xCAFE_BABE {
            return Err(r.error("bad magic"));
        }
        let minor_version = r.u2()?;
        let major_version = r.u2()?;
        let cp = ConstantPool::parse(&mut r)?;
        let access_flags = r.u2()?;
        let this_class = cp.class_name(r.u2()?)?;
        let super_class = cp.opt_class_name(r.u2()?)?;
        let n = r.u2()?;
        let mut interfaces = Vec::with_capacity(n as usize);
        for _ in 0..n {
            interfaces.push(cp.class_name(r.u2()?)?);
        }
        let n = r.u2()?;
        let mut fields = Vec::with_capacity(n as usize);
        for _ in 0..n {
            fields.push(parse_field(&mut r, &cp)?);
        }
        let n = r.u2()?;
        let mut methods = Vec::with_capacity(n as usize);
        for _ in 0..n {
            methods.push(parse_method(&mut r, &cp)?);
        }

        let mut class = ClassFile {
            minor_version,
            major_version,
            access_flags,
            this_class,
            super_class,
            interfaces,
            fields,
            methods,
            signature: None,
            source_file: None,
            inner_classes: Vec::new(),
            enclosing_method: None,
            nest_host: None,
            nest_members: Vec::new(),
            permitted_subclasses: Vec::new(),
            record_components: None,
            module: None,
            module_packages: Vec::new(),
            module_main_class: None,
            deprecated: false,
            synthetic_attribute: false,
            annotations: Annotations::default(),
            other_attributes: Vec::new(),
            constant_pool: ConstantPool::empty(),
        };
        class.other_attributes = parse_attributes(&mut r, &cp, |name, mut a| {
            match name {
                "Signature" => class.signature = Some(cp.utf8(a.u2()?)?),
                "SourceFile" => class.source_file = Some(cp.utf8(a.u2()?)?),
                "InnerClasses" => {
                    let n = a.u2()?;
                    class.inner_classes = (0..n)
                        .map(|_| {
                            Ok(InnerClass {
                                inner_class: cp.class_name(a.u2()?)?,
                                outer_class: cp.opt_class_name(a.u2()?)?,
                                inner_name: cp.opt_utf8(a.u2()?)?,
                                access_flags: a.u2()?,
                            })
                        })
                        .collect::<Result<_>>()?;
                }
                "EnclosingMethod" => {
                    let class_name = cp.class_name(a.u2()?)?;
                    let m = a.u2()?;
                    class.enclosing_method = Some(EnclosingMethod {
                        class: class_name,
                        method: if m == 0 {
                            None
                        } else {
                            Some(cp.name_and_type(m)?)
                        },
                    });
                }
                "NestHost" => class.nest_host = Some(cp.class_name(a.u2()?)?),
                "NestMembers" => class.nest_members = class_list(&mut a, &cp)?,
                "PermittedSubclasses" => class.permitted_subclasses = class_list(&mut a, &cp)?,
                "Module" => class.module = Some(parse_module(&mut a, &cp)?),
                "ModulePackages" => {
                    let n = a.u2()?;
                    class.module_packages = (0..n)
                        .map(|_| cp.package_name(a.u2()?))
                        .collect::<Result<_>>()?;
                }
                "ModuleMainClass" => class.module_main_class = Some(cp.class_name(a.u2()?)?),
                "Record" => {
                    let n = a.u2()?;
                    let mut components = Vec::with_capacity(n as usize);
                    for _ in 0..n {
                        components.push(parse_record_component(&mut a, &cp)?);
                    }
                    class.record_components = Some(components);
                }
                "Deprecated" => class.deprecated = true,
                "Synthetic" => class.synthetic_attribute = true,
                _ => {
                    if !class.annotations.parse_attribute(name, &mut a, &cp)? {
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        })?;
        class.constant_pool = cp;
        Ok(class)
    }

    pub fn is_interface(&self) -> bool {
        self.access_flags & access::INTERFACE != 0
    }

    pub fn is_annotation(&self) -> bool {
        self.access_flags & access::ANNOTATION != 0
    }

    pub fn is_enum(&self) -> bool {
        self.access_flags & access::ENUM != 0
    }

    pub fn is_module(&self) -> bool {
        self.access_flags & access::MODULE != 0
    }

    pub fn is_synthetic(&self) -> bool {
        self.access_flags & access::SYNTHETIC != 0 || self.synthetic_attribute
    }

    /// The `InnerClasses` entry describing this class itself, if it is nested.
    pub fn self_inner_class(&self) -> Option<&InnerClass<'a>> {
        self.inner_classes
            .iter()
            .find(|ic| ic.inner_class == self.this_class)
    }

    /// The `@kotlin.Metadata` annotation, if present.
    pub fn kotlin_metadata_annotation(&self) -> Option<&Annotation<'a>> {
        self.annotations
            .visible
            .iter()
            .find(|a| a.type_descriptor == "Lkotlin/Metadata;")
    }
}

/// Walks an attribute table. `handle` returns `false` for attributes it does not know; those are
/// returned raw. Each handler gets a reader bounded by the attribute's declared length.
fn parse_attributes<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
    mut handle: impl FnMut(&str, Reader<'a>) -> Result<bool>,
) -> Result<Vec<RawAttribute<'a>>> {
    let n = r.u2()?;
    let mut other = Vec::new();
    for _ in 0..n {
        let name_index = r.u2()?;
        let len = r.u4()? as usize;
        let body = r.sub(len)?;
        let name = cp.utf8(name_index)?;
        if !handle(&name, body)? {
            other.push(RawAttribute {
                name,
                data: body.remaining(),
            });
        }
    }
    Ok(other)
}

fn parse_module<'a>(a: &mut Reader<'a>, cp: &ConstantPool<'a>) -> Result<ModuleAttribute<'a>> {
    let name = cp.module_name(a.u2()?)?;
    let flags = a.u2()?;
    let version = cp.opt_utf8(a.u2()?)?;
    let n = a.u2()?;
    let mut requires = Vec::with_capacity(n as usize);
    for _ in 0..n {
        requires.push(ModuleRequires {
            module: cp.module_name(a.u2()?)?,
            flags: a.u2()?,
            version: cp.opt_utf8(a.u2()?)?,
        });
    }
    let exports_like = |a: &mut Reader<'a>| -> Result<Vec<ModuleExports<'a>>> {
        let n = a.u2()?;
        (0..n)
            .map(|_| {
                let package = cp.package_name(a.u2()?)?;
                let flags = a.u2()?;
                let m = a.u2()?;
                let to = (0..m)
                    .map(|_| cp.module_name(a.u2()?))
                    .collect::<Result<_>>()?;
                Ok(ModuleExports { package, flags, to })
            })
            .collect()
    };
    let exports = exports_like(a)?;
    let opens = exports_like(a)?;
    let uses = class_list(a, cp)?;
    let n = a.u2()?;
    let mut provides = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let service = cp.class_name(a.u2()?)?;
        provides.push((service, class_list(a, cp)?));
    }
    Ok(ModuleAttribute {
        name,
        flags,
        version,
        requires,
        exports,
        opens,
        uses,
        provides,
    })
}

fn class_list<'a>(a: &mut Reader<'a>, cp: &ConstantPool<'a>) -> Result<Vec<Cow<'a, str>>> {
    let n = a.u2()?;
    (0..n).map(|_| cp.class_name(a.u2()?)).collect()
}

fn parse_field<'a>(r: &mut Reader<'a>, cp: &ConstantPool<'a>) -> Result<FieldInfo<'a>> {
    let access_flags = r.u2()?;
    let name = cp.utf8(r.u2()?)?;
    let descriptor = cp.utf8(r.u2()?)?;
    let mut f = FieldInfo {
        access_flags,
        name,
        descriptor,
        signature: None,
        constant_value: None,
        deprecated: false,
        synthetic_attribute: false,
        annotations: Annotations::default(),
        other_attributes: Vec::new(),
    };
    f.other_attributes = parse_attributes(r, cp, |name, mut a| {
        match name {
            "Signature" => f.signature = Some(cp.utf8(a.u2()?)?),
            "ConstantValue" => f.constant_value = Some(cp.constant(a.u2()?)?),
            "Deprecated" => f.deprecated = true,
            "Synthetic" => f.synthetic_attribute = true,
            _ => return f.annotations.parse_attribute(name, &mut a, cp),
        }
        Ok(true)
    })?;
    Ok(f)
}

fn parse_method<'a>(r: &mut Reader<'a>, cp: &ConstantPool<'a>) -> Result<MethodInfo<'a>> {
    let access_flags = r.u2()?;
    let name = cp.utf8(r.u2()?)?;
    let descriptor = cp.utf8(r.u2()?)?;
    let mut m = MethodInfo {
        access_flags,
        name,
        descriptor,
        signature: None,
        exceptions: Vec::new(),
        parameters: None,
        annotation_default: None,
        visible_parameter_annotations: None,
        invisible_parameter_annotations: None,
        deprecated: false,
        synthetic_attribute: false,
        has_code: false,
        annotations: Annotations::default(),
        other_attributes: Vec::new(),
    };
    m.other_attributes = parse_attributes(r, cp, |name, mut a| {
        match name {
            "Signature" => m.signature = Some(cp.utf8(a.u2()?)?),
            "Exceptions" => m.exceptions = class_list(&mut a, cp)?,
            "MethodParameters" => {
                let n = a.u1()?;
                m.parameters = Some(
                    (0..n)
                        .map(|_| {
                            Ok(MethodParameter {
                                name: cp.opt_utf8(a.u2()?)?,
                                access_flags: a.u2()?,
                            })
                        })
                        .collect::<Result<_>>()?,
                );
            }
            "AnnotationDefault" => m.annotation_default = Some(parse_element_value(&mut a, cp, 0)?),
            "RuntimeVisibleParameterAnnotations" => {
                m.visible_parameter_annotations = Some(parse_parameter_annotations(&mut a, cp)?)
            }
            "RuntimeInvisibleParameterAnnotations" => {
                m.invisible_parameter_annotations = Some(parse_parameter_annotations(&mut a, cp)?)
            }
            "Deprecated" => m.deprecated = true,
            "Synthetic" => m.synthetic_attribute = true,
            "Code" => {
                m.has_code = true;
                return Ok(false);
            }
            _ => return m.annotations.parse_attribute(name, &mut a, cp),
        }
        Ok(true)
    })?;
    Ok(m)
}

fn parse_record_component<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
) -> Result<RecordComponent<'a>> {
    let name = cp.utf8(r.u2()?)?;
    let descriptor = cp.utf8(r.u2()?)?;
    let mut c = RecordComponent {
        name,
        descriptor,
        signature: None,
        annotations: Annotations::default(),
        other_attributes: Vec::new(),
    };
    c.other_attributes = parse_attributes(r, cp, |name, mut a| {
        match name {
            "Signature" => c.signature = Some(cp.utf8(a.u2()?)?),
            _ => return c.annotations.parse_attribute(name, &mut a, cp),
        }
        Ok(true)
    })?;
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::signature::*;
    use super::*;

    const FIXTURE: &[u8] = include_bytes!("../../tests/fixtures/java/fx/Fixture.class");

    #[test]
    fn parses_javac_fixture() {
        let c = ClassFile::parse(FIXTURE).unwrap();
        assert_eq!(c.major_version, 65);
        assert_eq!(c.this_class, "fx/Fixture");
        assert_eq!(c.super_class.as_deref(), Some("java/lang/Object"));
        assert_eq!(c.interfaces, ["java/lang/Comparable"]);
        let sig = parse_class_signature(c.signature.as_deref().unwrap()).unwrap();
        assert_eq!(sig.type_parameters[0].name, "K");
        assert_eq!(c.permitted_subclasses, Vec::<Cow<str>>::new());
        assert!(c.nest_members.iter().any(|m| m == "fx/Fixture$Circle"));

        let info = &c.annotations.invisible[0];
        assert_eq!(info.type_descriptor, "Lfx/Info;");
        assert_eq!(
            info.element("name"),
            Some(&ElementValue::String("cls".into()))
        );
        assert_eq!(
            info.element("values"),
            Some(&ElementValue::Array(vec![ElementValue::Int(3)]))
        );

        let konst = c.fields.iter().find(|f| f.name == "CONST").unwrap();
        assert_eq!(konst.constant_value, Some(Constant::Integer(42)));
        let sconst = c.fields.iter().find(|f| f.name == "SCONST").unwrap();
        assert_eq!(
            sconst.constant_value,
            Some(Constant::String("he\0llo\u{1F600}".into()))
        );

        let names = c.fields.iter().find(|f| f.name == "names").unwrap();
        assert!(names.deprecated);
        assert_eq!(
            names.annotations.visible[0].type_descriptor,
            "Ljava/lang/Deprecated;"
        );
        let ta = &names.annotations.visible_type[0];
        assert_eq!(ta.target, TypeAnnotationTarget::Empty { target_type: 0x13 });
        assert_eq!(ta.type_path, [TypePathStep::TypeArgument(0)]);
        assert_eq!(ta.annotation.type_descriptor, "Lfx/Nullable;");

        let entries = c.fields.iter().find(|f| f.name == "entries").unwrap();
        let JavaType::Array(inner) =
            parse_field_signature(entries.signature.as_deref().unwrap()).unwrap()
        else {
            panic!()
        };
        let JavaType::Class(ct) = *inner else {
            panic!()
        };
        assert_eq!(ct.internal_name(), "fx/Fixture$Gen");
        assert!(matches!(
            ct.segments[0].type_arguments[1],
            TypeArgument::Extends(JavaType::TypeVariable("V"))
        ));

        let run = c.methods.iter().find(|m| m.name == "run").unwrap();
        assert!(run.has_code);
        assert_eq!(
            run.exceptions,
            ["java/io/IOException", "java/lang/Exception"]
        );
        let params = run.parameters.as_ref().unwrap();
        assert_eq!(params[0].name.as_deref(), Some("count"));
        assert_eq!(params[0].access_flags, access::FINAL);
        let pa = run.invisible_parameter_annotations.as_ref().unwrap();
        assert_eq!(pa[0][0].type_descriptor, "Lfx/Info;");
        let ms = parse_method_signature(run.signature.as_deref().unwrap()).unwrap();
        assert_eq!(ms.throws.len(), 2);
        assert!(c
            .inner_classes
            .iter()
            .any(|ic| ic.inner_class == "fx/Fixture$1" && ic.inner_name.is_none()));
    }

    #[test]
    fn parses_record_enum_annotation_anonymous() {
        let circle = ClassFile::parse(include_bytes!(
            "../../tests/fixtures/java/fx/Fixture$Circle.class"
        ))
        .unwrap();
        let comps = circle.record_components.as_ref().unwrap();
        assert_eq!(comps.len(), 2);
        assert_eq!(comps[0].name, "name");
        assert_eq!(
            comps[0].annotations.visible_type[0]
                .annotation
                .type_descriptor,
            "Lfx/Nullable;"
        );
        assert_eq!(comps[1].descriptor, "I");

        let shape = ClassFile::parse(include_bytes!(
            "../../tests/fixtures/java/fx/Fixture$Shape.class"
        ))
        .unwrap();
        assert_eq!(
            shape.permitted_subclasses,
            ["fx/Fixture$Circle", "fx/Fixture$Square"]
        );
        assert_eq!(shape.nest_host.as_deref(), Some("fx/Fixture"));

        let anon = ClassFile::parse(include_bytes!(
            "../../tests/fixtures/java/fx/Fixture$1.class"
        ))
        .unwrap();
        let em = anon.enclosing_method.as_ref().unwrap();
        assert_eq!(em.class, "fx/Fixture");
        assert_eq!(em.method.as_ref().unwrap().0, "run");

        let info =
            ClassFile::parse(include_bytes!("../../tests/fixtures/java/fx/Info.class")).unwrap();
        assert!(info.is_annotation());
        let default = |n: &str| {
            info.methods
                .iter()
                .find(|m| m.name == n)
                .unwrap()
                .annotation_default
                .clone()
                .unwrap()
        };
        assert_eq!(default("name"), ElementValue::String("dflt".into()));
        assert_eq!(
            default("values"),
            ElementValue::Array(vec![ElementValue::Int(1), ElementValue::Int(2)])
        );
        assert_eq!(
            default("kind"),
            ElementValue::Enum {
                type_descriptor: "Ljava/lang/annotation/ElementType;".into(),
                const_name: "FIELD".into()
            }
        );
        assert_eq!(
            default("type"),
            ElementValue::Class("Ljava/lang/Object;".into())
        );
        assert!(
            matches!(default("nested"), ElementValue::Annotation(a) if a.type_descriptor == "Ljava/lang/annotation/Retention;")
        );
        assert_eq!(default("c"), ElementValue::Char('x' as u16));
        assert_eq!(default("l"), ElementValue::Long(1 << 40));
        assert_eq!(default("d"), ElementValue::Double(2.5));
    }

    #[test]
    fn truncation_and_corruption_never_panic() {
        for len in 0..FIXTURE.len() {
            assert!(ClassFile::parse(&FIXTURE[..len]).is_err());
        }
        let mut bytes = FIXTURE.to_vec();
        for i in 0..bytes.len() {
            for delta in [1u8, 0x80, 0xFF] {
                let orig = bytes[i];
                bytes[i] = orig.wrapping_add(delta);
                let _ = ClassFile::parse(&bytes);
                bytes[i] = orig;
            }
        }
    }
}
