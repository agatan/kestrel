//! Deterministic JVM header class writer. Constant pool entries are interned in first-use order.
use super::{
    access, Annotation, Annotations, Constant, ElementValue, InnerClass, MethodParameter,
    TypeAnnotationTarget, TypePathStep,
};
use crate::error::{Error, Result};
use std::collections::HashMap;

fn error(s: &str) -> Error {
    Error::MalformedClass {
        offset: 0,
        reason: s.into(),
    }
}
fn u2(b: &mut Vec<u8>, n: u16) {
    b.extend(n.to_be_bytes());
}
fn u4(b: &mut Vec<u8>, n: u32) {
    b.extend(n.to_be_bytes());
}
fn count(b: &mut Vec<u8>, n: usize) -> Result<()> {
    u2(
        b,
        u16::try_from(n).map_err(|_| error("class file count exceeds u16"))?,
    );
    Ok(())
}
#[derive(Default)]
struct Pool {
    entries: Vec<Vec<u8>>,
    indices: HashMap<Vec<u8>, u16>,
}
impl Pool {
    fn intern(&mut self, b: Vec<u8>, wide: bool) -> Result<u16> {
        if let Some(i) = self.indices.get(&b) {
            return Ok(*i);
        }
        let n = self.entries.len() + 1;
        if n + usize::from(wide) >= 65535 {
            return Err(error("constant pool exceeds u16"));
        }
        self.indices.insert(b.clone(), n as u16);
        self.entries.push(b);
        if wide {
            self.entries.push(Vec::new());
        }
        Ok(n as u16)
    }
    fn utf(&mut self, s: &str) -> Result<u16> {
        let mut bytes = Vec::new();
        for c in s.encode_utf16() {
            match c {
                1..=0x7f => bytes.push(c as u8),
                0..=0x7ff => {
                    bytes.push((0xc0 | c >> 6) as u8);
                    bytes.push((0x80 | c & 63) as u8);
                }
                _ => {
                    bytes.push((0xe0 | c >> 12) as u8);
                    bytes.push((0x80 | c >> 6 & 63) as u8);
                    bytes.push((0x80 | c & 63) as u8);
                }
            }
        }
        let mut b = vec![1];
        count(&mut b, bytes.len())?;
        b.extend(bytes);
        self.intern(b, false)
    }
    fn class(&mut self, s: &str) -> Result<u16> {
        let i = self.utf(s)?;
        let mut b = vec![7];
        u2(&mut b, i);
        self.intern(b, false)
    }
    fn constant(&mut self, v: &Constant<'_>) -> Result<u16> {
        let (tag, data, wide) = match v {
            Constant::Integer(v) => (3, v.to_be_bytes().to_vec(), false),
            Constant::Float(v) => (4, v.to_bits().to_be_bytes().to_vec(), false),
            Constant::Long(v) => (5, v.to_be_bytes().to_vec(), true),
            Constant::Double(v) => (6, v.to_bits().to_be_bytes().to_vec(), true),
            Constant::String(s) => {
                let i = self.utf(s)?;
                (8, i.to_be_bytes().to_vec(), false)
            }
        };
        let mut b = vec![tag];
        b.extend(data);
        self.intern(b, wide)
    }
}
type Attributes = Vec<(String, Vec<u8>)>;
fn attr(pool: &mut Pool, out: &mut Vec<u8>, attrs: Attributes) -> Result<()> {
    count(out, attrs.len())?;
    for (name, data) in attrs {
        u2(out, pool.utf(&name)?);
        u4(
            out,
            u32::try_from(data.len()).map_err(|_| error("attribute exceeds u32"))?,
        );
        out.extend(data);
    }
    Ok(())
}
fn markers(a: &mut Attributes, deprecated: bool, synthetic: bool) {
    if deprecated {
        a.push(("Deprecated".into(), Vec::new()));
    }
    if synthetic {
        a.push(("Synthetic".into(), Vec::new()));
    }
}
fn signature(pool: &mut Pool, a: &mut Attributes, s: &Option<String>) -> Result<()> {
    if let Some(s) = s {
        a.push(("Signature".into(), pool.utf(s)?.to_be_bytes().to_vec()));
    }
    Ok(())
}
fn annotation(pool: &mut Pool, b: &mut Vec<u8>, a: &Annotation<'_>, depth: usize) -> Result<()> {
    if depth > 128 {
        return Err(error("annotation nesting exceeds 128"));
    }
    u2(b, pool.utf(&a.type_descriptor)?);
    count(b, a.elements.len())?;
    for (n, v) in &a.elements {
        u2(b, pool.utf(n)?);
        element(pool, b, v, depth + 1)?;
    }
    Ok(())
}
fn element(pool: &mut Pool, b: &mut Vec<u8>, v: &ElementValue<'_>, depth: usize) -> Result<()> {
    if depth > 128 {
        return Err(error("annotation nesting exceeds 128"));
    }
    let (tag, c) = match v {
        ElementValue::Byte(v) => (b'B', Constant::Integer(*v as i32)),
        ElementValue::Char(v) => (b'C', Constant::Integer(*v as i32)),
        ElementValue::Short(v) => (b'S', Constant::Integer(*v as i32)),
        ElementValue::Int(v) => (b'I', Constant::Integer(*v)),
        ElementValue::Boolean(v) => (b'Z', Constant::Integer(i32::from(*v))),
        ElementValue::Long(v) => (b'J', Constant::Long(*v)),
        ElementValue::Float(v) => (b'F', Constant::Float(*v)),
        ElementValue::Double(v) => (b'D', Constant::Double(*v)),
        ElementValue::String(s) => {
            b.push(b's');
            u2(b, pool.utf(s)?);
            return Ok(());
        }
        ElementValue::Class(s) => {
            b.push(b'c');
            u2(b, pool.utf(s)?);
            return Ok(());
        }
        ElementValue::Enum {
            type_descriptor,
            const_name,
        } => {
            b.push(b'e');
            u2(b, pool.utf(type_descriptor)?);
            u2(b, pool.utf(const_name)?);
            return Ok(());
        }
        ElementValue::Annotation(a) => {
            b.push(b'@');
            return annotation(pool, b, a, depth + 1);
        }
        ElementValue::Array(v) => {
            b.push(b'[');
            count(b, v.len())?;
            for v in v {
                element(pool, b, v, depth + 1)?;
            }
            return Ok(());
        }
    };
    b.push(tag);
    u2(b, pool.constant(&c)?);
    Ok(())
}
fn annotations(pool: &mut Pool, a: &mut Attributes, v: &Annotations<'_>) -> Result<()> {
    for (name, items) in [
        ("RuntimeVisibleAnnotations", &v.visible),
        ("RuntimeInvisibleAnnotations", &v.invisible),
    ] {
        if !items.is_empty() {
            let mut b = Vec::new();
            count(&mut b, items.len())?;
            for i in items {
                annotation(pool, &mut b, i, 0)?;
            }
            a.push((name.into(), b));
        }
    }
    for (name, items) in [
        ("RuntimeVisibleTypeAnnotations", &v.visible_type),
        ("RuntimeInvisibleTypeAnnotations", &v.invisible_type),
    ] {
        if items.is_empty() {
            continue;
        }
        let mut b = Vec::new();
        count(&mut b, items.len())?;
        for item in items {
            match &item.target {
                TypeAnnotationTarget::TypeParameter { target_type, index } => {
                    b.extend([*target_type, *index])
                }
                TypeAnnotationTarget::Supertype { index } => {
                    b.push(0x10);
                    u2(&mut b, *index);
                }
                TypeAnnotationTarget::TypeParameterBound {
                    target_type,
                    type_parameter,
                    bound,
                } => b.extend([*target_type, *type_parameter, *bound]),
                TypeAnnotationTarget::Empty { target_type } => b.push(*target_type),
                TypeAnnotationTarget::FormalParameter { index } => b.extend([0x16, *index]),
                TypeAnnotationTarget::Throws { index } => {
                    b.push(0x17);
                    u2(&mut b, *index);
                }
                TypeAnnotationTarget::LocalVar { target_type, table } => {
                    b.push(*target_type);
                    count(&mut b, table.len())?;
                    for e in table {
                        u2(&mut b, e.start_pc);
                        u2(&mut b, e.length);
                        u2(&mut b, e.index);
                    }
                }
                TypeAnnotationTarget::Catch {
                    exception_table_index,
                } => {
                    b.push(0x42);
                    u2(&mut b, *exception_table_index);
                }
                TypeAnnotationTarget::Offset {
                    target_type,
                    offset,
                } => {
                    b.push(*target_type);
                    u2(&mut b, *offset);
                }
                TypeAnnotationTarget::TypeArgument {
                    target_type,
                    offset,
                    index,
                } => {
                    b.push(*target_type);
                    u2(&mut b, *offset);
                    b.push(*index);
                }
            }
            b.push(u8::try_from(item.type_path.len()).map_err(|_| error("type path exceeds u8"))?);
            for step in &item.type_path {
                match step {
                    TypePathStep::Array => b.extend([0, 0]),
                    TypePathStep::Nested => b.extend([1, 0]),
                    TypePathStep::WildcardBound => b.extend([2, 0]),
                    TypePathStep::TypeArgument(i) => b.extend([3, *i]),
                }
            }
            annotation(pool, &mut b, &item.annotation, 0)?;
        }
        a.push((name.into(), b));
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub struct FieldWriter {
    pub access_flags: u16,
    pub name: String,
    pub descriptor: String,
    pub signature: Option<String>,
    pub constant_value: Option<Constant<'static>>,
    pub annotations: Annotations<'static>,
    pub deprecated: bool,
    pub synthetic_attribute: bool,
}
impl FieldWriter {
    pub fn new(name: impl Into<String>, descriptor: impl Into<String>, access_flags: u16) -> Self {
        Self {
            access_flags,
            name: name.into(),
            descriptor: descriptor.into(),
            signature: None,
            constant_value: None,
            annotations: Annotations::default(),
            deprecated: false,
            synthetic_attribute: false,
        }
    }
}
#[derive(Clone, Debug)]
pub struct MethodWriter {
    pub access_flags: u16,
    pub name: String,
    pub descriptor: String,
    pub signature: Option<String>,
    pub annotations: Annotations<'static>,
    pub deprecated: bool,
    pub synthetic_attribute: bool,
    pub parameter_annotations: Vec<Vec<Annotation<'static>>>,
    pub invisible_parameter_annotations: Vec<Vec<Annotation<'static>>>,
    pub annotation_default: Option<ElementValue<'static>>,
    pub exceptions: Vec<String>,
    pub parameters: Option<Vec<MethodParameter<'static>>>,
}
impl MethodWriter {
    pub fn new(name: impl Into<String>, descriptor: impl Into<String>, access_flags: u16) -> Self {
        Self {
            access_flags,
            name: name.into(),
            descriptor: descriptor.into(),
            signature: None,
            annotations: Annotations::default(),
            deprecated: false,
            synthetic_attribute: false,
            parameter_annotations: Vec::new(),
            invisible_parameter_annotations: Vec::new(),
            annotation_default: None,
            exceptions: Vec::new(),
            parameters: None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct ClassWriter {
    pub major_version: u16,
    pub access_flags: u16,
    pub name: String,
    pub super_name: Option<String>,
    pub interfaces: Vec<String>,
    pub fields: Vec<FieldWriter>,
    pub methods: Vec<MethodWriter>,
    pub signature: Option<String>,
    pub source_file: Option<String>,
    pub inner_classes: Vec<InnerClass<'static>>,
    pub annotations: Annotations<'static>,
    pub deprecated: bool,
    pub synthetic_attribute: bool,
}
impl ClassWriter {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            major_version: 52,
            access_flags: access::PUBLIC | access::SUPER,
            name: name.into(),
            super_name: Some("java/lang/Object".into()),
            interfaces: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            signature: None,
            source_file: None,
            inner_classes: Vec::new(),
            annotations: Annotations::default(),
            deprecated: false,
            synthetic_attribute: false,
        }
    }
    pub fn write(&self) -> Result<Vec<u8>> {
        let mut p = Pool::default();
        let mut b = Vec::new();
        u2(&mut b, self.access_flags);
        u2(&mut b, p.class(&self.name)?);
        u2(
            &mut b,
            match &self.super_name {
                Some(s) => p.class(s)?,
                None => 0,
            },
        );
        count(&mut b, self.interfaces.len())?;
        for i in &self.interfaces {
            u2(&mut b, p.class(i)?);
        }
        count(&mut b, self.fields.len())?;
        for f in &self.fields {
            u2(&mut b, f.access_flags);
            u2(&mut b, p.utf(&f.name)?);
            u2(&mut b, p.utf(&f.descriptor)?);
            let mut a = Vec::new();
            signature(&mut p, &mut a, &f.signature)?;
            if let Some(v) = &f.constant_value {
                a.push((
                    "ConstantValue".into(),
                    p.constant(v)?.to_be_bytes().to_vec(),
                ));
            }
            annotations(&mut p, &mut a, &f.annotations)?;
            markers(&mut a, f.deprecated, f.synthetic_attribute);
            attr(&mut p, &mut b, a)?;
        }
        count(&mut b, self.methods.len())?;
        for m in &self.methods {
            let slots = parameter_slots(&m.descriptor, m.access_flags & access::STATIC == 0)?;
            u2(&mut b, m.access_flags);
            u2(&mut b, p.utf(&m.name)?);
            u2(&mut b, p.utf(&m.descriptor)?);
            let mut a = Vec::new();
            signature(&mut p, &mut a, &m.signature)?;
            annotations(&mut p, &mut a, &m.annotations)?;
            markers(&mut a, m.deprecated, m.synthetic_attribute);
            for (name, items) in [
                (
                    "RuntimeVisibleParameterAnnotations",
                    &m.parameter_annotations,
                ),
                (
                    "RuntimeInvisibleParameterAnnotations",
                    &m.invisible_parameter_annotations,
                ),
            ] {
                if items.iter().any(|annotations| !annotations.is_empty()) {
                    let mut d = vec![u8::try_from(items.len())
                        .map_err(|_| error("parameter count exceeds u8"))?];
                    for v in items {
                        count(&mut d, v.len())?;
                        for i in v {
                            annotation(&mut p, &mut d, i, 0)?;
                        }
                    }
                    a.push((name.into(), d));
                }
            }
            if let Some(parameters) = &m.parameters {
                let mut d = vec![u8::try_from(parameters.len())
                    .map_err(|_| error("parameter count exceeds u8"))?];
                for parameter in parameters {
                    u2(
                        &mut d,
                        match &parameter.name {
                            Some(name) => p.utf(name)?,
                            None => 0,
                        },
                    );
                    u2(&mut d, parameter.access_flags);
                }
                a.push(("MethodParameters".into(), d));
            }
            if let Some(v) = &m.annotation_default {
                let mut d = Vec::new();
                element(&mut p, &mut d, v, 0)?;
                a.push(("AnnotationDefault".into(), d));
            }
            if !m.exceptions.is_empty() {
                let mut d = Vec::new();
                count(&mut d, m.exceptions.len())?;
                for e in &m.exceptions {
                    u2(&mut d, p.class(e)?);
                }
                a.push(("Exceptions".into(), d));
            }
            if m.access_flags & (access::ABSTRACT | access::NATIVE) == 0 {
                let mut d = Vec::new();
                u2(&mut d, 1);
                u2(&mut d, slots);
                u4(&mut d, 2);
                d.extend([0x01, 0xbf]);
                u2(&mut d, 0);
                u2(&mut d, 0);
                a.push(("Code".into(), d));
            }
            attr(&mut p, &mut b, a)?;
        }
        let mut a = Vec::new();
        signature(&mut p, &mut a, &self.signature)?;
        if let Some(s) = &self.source_file {
            a.push(("SourceFile".into(), p.utf(s)?.to_be_bytes().to_vec()));
        }
        annotations(&mut p, &mut a, &self.annotations)?;
        markers(&mut a, self.deprecated, self.synthetic_attribute);
        if !self.inner_classes.is_empty() {
            let mut d = Vec::new();
            count(&mut d, self.inner_classes.len())?;
            for i in &self.inner_classes {
                u2(&mut d, p.class(&i.inner_class)?);
                u2(
                    &mut d,
                    match &i.outer_class {
                        Some(s) => p.class(s)?,
                        None => 0,
                    },
                );
                u2(
                    &mut d,
                    match &i.inner_name {
                        Some(s) => p.utf(s)?,
                        None => 0,
                    },
                );
                u2(&mut d, i.access_flags);
            }
            a.push(("InnerClasses".into(), d));
        }
        attr(&mut p, &mut b, a)?;
        let mut out = Vec::new();
        u4(&mut out, 0xcafebabe);
        u2(&mut out, 0);
        u2(&mut out, self.major_version);
        count(&mut out, p.entries.len() + 1)?;
        for e in p.entries {
            out.extend(e);
        }
        out.extend(b);
        Ok(out)
    }
}
/// Validates the descriptor and computes max_locals for the throwing stub.
fn parameter_slots(d: &str, receiver: bool) -> Result<u16> {
    fn ty(chars: &mut std::str::Bytes<'_>, c: u8) -> Result<u16> {
        match c {
            b'B' | b'C' | b'F' | b'I' | b'S' | b'Z' => Ok(1),
            b'J' | b'D' => Ok(2),
            b'L' => {
                let mut nonempty = false;
                loop {
                    match chars.next() {
                        Some(b';') if nonempty => return Ok(1),
                        Some(b';' | b'[' | b'.' | b'(' | b')') | None => {
                            return Err(error("invalid object descriptor"))
                        }
                        Some(_) => nonempty = true,
                    }
                }
            }
            b'[' => {
                let mut c = chars
                    .next()
                    .ok_or_else(|| error("invalid array descriptor"))?;
                let mut dimensions = 1;
                while c == b'[' {
                    dimensions += 1;
                    c = chars
                        .next()
                        .ok_or_else(|| error("invalid array descriptor"))?;
                }
                if dimensions > 255 {
                    return Err(error("array descriptor exceeds 255 dimensions"));
                }
                ty(chars, c)?;
                Ok(1)
            }
            _ => Err(error("invalid type descriptor")),
        }
    }
    let mut chars = d.bytes();
    if chars.next() != Some(b'(') {
        return Err(error("invalid method descriptor"));
    }
    let mut slots = u16::from(receiver);
    loop {
        let c = chars
            .next()
            .ok_or_else(|| error("unterminated method descriptor"))?;
        if c == b')' {
            break;
        }
        slots = slots
            .checked_add(ty(&mut chars, c)?)
            .ok_or_else(|| error("parameter slots overflow"))?;
        if slots > 255 {
            return Err(error("method parameter length exceeds 255 slots"));
        }
    }
    let c = chars
        .next()
        .ok_or_else(|| error("missing return descriptor"))?;
    if c != b'V' {
        ty(&mut chars, c)?;
    }
    if chars.next().is_some() {
        return Err(error("trailing method descriptor data"));
    }
    Ok(slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classfile::{ClassFile, TypeAnnotation};
    #[test]
    fn roundtrip_header_attributes() {
        let annotation = Annotation {
            type_descriptor: "Ltest/Ann;".into(),
            elements: vec![
                ("text".into(), ElementValue::String("a\0😀".into())),
                (
                    "values".into(),
                    ElementValue::Array(vec![
                        ElementValue::Long(i64::MIN),
                        ElementValue::Double(1.5),
                        ElementValue::Boolean(true),
                    ]),
                ),
                (
                    "kind".into(),
                    ElementValue::Enum {
                        type_descriptor: "Ltest/Kind;".into(),
                        const_name: "A".into(),
                    },
                ),
                ("klass".into(), ElementValue::Class("[I".into())),
            ],
        };
        let mut c = ClassWriter::new("test/Outer$Inner");
        c.signature = Some("<T:Ljava/lang/Object;>Ljava/lang/Object;".into());
        c.source_file = Some("Outer.kt".into());
        c.deprecated = true;
        c.synthetic_attribute = true;
        c.annotations.visible.push(annotation.clone());
        c.inner_classes.push(InnerClass {
            inner_class: c.name.clone().into(),
            outer_class: Some("test/Outer".into()),
            inner_name: Some("Inner".into()),
            access_flags: access::PUBLIC | access::STATIC,
        });
        let mut field = FieldWriter::new(
            "answer",
            "J",
            access::PUBLIC | access::STATIC | access::FINAL,
        );
        field.constant_value = Some(Constant::Long(42));
        field.annotations.invisible.push(annotation.clone());
        c.fields.push(field);
        let mut method = MethodWriter::new(
            "m",
            "(JD[Ljava/lang/String;)Ljava/lang/String;",
            access::PUBLIC,
        );
        method.signature = Some("(JD[Ljava/lang/String;)TT;".into());
        method.parameter_annotations = vec![vec![annotation.clone()], vec![], vec![]];
        method.invisible_parameter_annotations = vec![vec![], vec![], vec![annotation.clone()]];
        method.exceptions.push("java/io/IOException".into());
        method.parameters = Some(vec![
            MethodParameter {
                name: Some("long".into()),
                access_flags: 0,
            },
            MethodParameter {
                name: None,
                access_flags: access::SYNTHETIC,
            },
            MethodParameter {
                name: Some("names".into()),
                access_flags: access::FINAL,
            },
        ]);
        method.annotations.invisible_type.push(TypeAnnotation {
            target: TypeAnnotationTarget::Empty { target_type: 0x14 },
            type_path: vec![],
            annotation: annotation.clone(),
        });
        c.methods.push(method);
        let mut abstract_method =
            MethodWriter::new("value", "()I", access::PUBLIC | access::ABSTRACT);
        abstract_method.annotation_default = Some(ElementValue::Int(4));
        c.methods.push(abstract_method);
        let bytes = c.write().unwrap();
        assert_eq!(bytes, c.write().unwrap());
        let decoded = ClassFile::parse(&bytes).unwrap();
        assert_eq!(decoded.this_class, c.name);
        assert!(decoded.deprecated);
        assert!(decoded.synthetic_attribute);
        assert_eq!(decoded.signature.as_deref(), c.signature.as_deref());
        assert_eq!(decoded.annotations, c.annotations);
        assert_eq!(decoded.inner_classes, c.inner_classes);
        assert_eq!(decoded.fields[0].constant_value, Some(Constant::Long(42)));
        assert_eq!(decoded.fields[0].annotations, c.fields[0].annotations);
        let m = &decoded.methods[0];
        assert_eq!(m.annotations, c.methods[0].annotations);
        assert_eq!(m.parameters, c.methods[0].parameters);
        assert_eq!(
            m.visible_parameter_annotations,
            Some(c.methods[0].parameter_annotations.clone())
        );
        assert_eq!(
            m.invisible_parameter_annotations,
            Some(c.methods[0].invisible_parameter_annotations.clone())
        );
        assert_eq!(m.exceptions, ["java/io/IOException"]);
        assert!(m.has_code);
        let code = m
            .other_attributes
            .iter()
            .find(|a| a.name == "Code")
            .unwrap()
            .data;
        assert_eq!(&code[..4], &[0, 1, 0, 6]);
        assert!(!decoded.methods[1].has_code);
        assert_eq!(
            decoded.methods[1].annotation_default,
            Some(ElementValue::Int(4))
        );
    }
    #[test]
    fn rejects_limits_and_invalid_descriptors() {
        let mut c = ClassWriter::new("test/Bad");
        c.fields.push(FieldWriter::new("x".repeat(65536), "I", 0));
        assert!(c.write().is_err());
        for descriptor in [
            "I", "([)V", "(Lbad)V", "(V)V", "()", "()[V", "()Vx", "(L;)V",
        ] {
            let mut c = ClassWriter::new("test/Bad");
            c.methods.push(MethodWriter::new("f", descriptor, 0));
            assert!(c.write().is_err(), "{descriptor}");
        }
    }
}
