//! Annotation structures (JVMS 4.7.16 - 4.7.22).

use std::borrow::Cow;

use super::constant_pool::ConstantPool;
use super::reader::Reader;
use crate::error::Result;

/// Nesting limit for annotation values; deeper input is rejected instead of overflowing the stack.
const MAX_DEPTH: u32 = 128;

#[derive(Clone, Debug, PartialEq)]
pub struct Annotation<'a> {
    /// Field descriptor of the annotation type, e.g. `Lkotlin/Metadata;`.
    pub type_descriptor: Cow<'a, str>,
    pub elements: Vec<(Cow<'a, str>, ElementValue<'a>)>,
}

impl<'a> Annotation<'a> {
    pub fn element(&self, name: &str) -> Option<&ElementValue<'a>> {
        self.elements
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ElementValue<'a> {
    Byte(i8),
    Char(u16),
    Double(f64),
    Float(f32),
    Int(i32),
    Long(i64),
    Short(i16),
    Boolean(bool),
    String(Cow<'a, str>),
    Enum {
        type_descriptor: Cow<'a, str>,
        const_name: Cow<'a, str>,
    },
    /// Return descriptor of the class literal (`Ljava/lang/String;`, `I`, `V`, `[I`).
    Class(Cow<'a, str>),
    Annotation(Annotation<'a>),
    Array(Vec<ElementValue<'a>>),
}

/// `type_annotation.target_type` / `target_info` (JVMS 4.7.20.1).
#[derive(Clone, Debug, PartialEq)]
pub enum TypeAnnotationTarget {
    /// 0x00 class type parameter, 0x01 method type parameter.
    TypeParameter { target_type: u8, index: u8 },
    /// 0x10: `65535` = superclass, otherwise index into `interfaces`.
    Supertype { index: u16 },
    /// 0x11 class / 0x12 method type parameter bound.
    TypeParameterBound {
        target_type: u8,
        type_parameter: u8,
        bound: u8,
    },
    /// 0x13 field/record component, 0x14 method return / constructed type, 0x15 receiver.
    Empty { target_type: u8 },
    /// 0x16
    FormalParameter { index: u8 },
    /// 0x17
    Throws { index: u16 },
    /// 0x40 local variable, 0x41 resource variable.
    LocalVar {
        target_type: u8,
        table: Vec<LocalVarTargetEntry>,
    },
    /// 0x42
    Catch { exception_table_index: u16 },
    /// 0x43 instanceof, 0x44 new, 0x45 `::new`, 0x46 `::name`.
    Offset { target_type: u8, offset: u16 },
    /// 0x47 cast, 0x48-0x4B type arguments of generic constructor/method invocations and references.
    TypeArgument {
        target_type: u8,
        offset: u16,
        index: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalVarTargetEntry {
    pub start_pc: u16,
    pub length: u16,
    pub index: u16,
}

/// One step of a `type_path` (JVMS 4.7.20.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypePathStep {
    /// 0: deeper in an array type.
    Array,
    /// 1: deeper in a nested type (`Outer.Inner`).
    Nested,
    /// 2: on the bound of a wildcard type argument.
    WildcardBound,
    /// 3: on the type argument with this index.
    TypeArgument(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TypeAnnotation<'a> {
    pub target: TypeAnnotationTarget,
    pub type_path: Vec<TypePathStep>,
    pub annotation: Annotation<'a>,
}

/// Annotations of one declaration, split by retention as in the class file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Annotations<'a> {
    pub visible: Vec<Annotation<'a>>,
    pub invisible: Vec<Annotation<'a>>,
    pub visible_type: Vec<TypeAnnotation<'a>>,
    pub invisible_type: Vec<TypeAnnotation<'a>>,
}

impl<'a> Annotations<'a> {
    /// Tries to consume one of the four annotation attributes. Returns `false` if `name` is not one.
    pub(crate) fn parse_attribute(
        &mut self,
        name: &str,
        r: &mut Reader<'a>,
        cp: &ConstantPool<'a>,
    ) -> Result<bool> {
        match name {
            "RuntimeVisibleAnnotations" => self.visible = parse_annotations(r, cp)?,
            "RuntimeInvisibleAnnotations" => self.invisible = parse_annotations(r, cp)?,
            "RuntimeVisibleTypeAnnotations" => self.visible_type = parse_type_annotations(r, cp)?,
            "RuntimeInvisibleTypeAnnotations" => {
                self.invisible_type = parse_type_annotations(r, cp)?
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn is_empty(&self) -> bool {
        self.visible.is_empty()
            && self.invisible.is_empty()
            && self.visible_type.is_empty()
            && self.invisible_type.is_empty()
    }

    /// Visible then invisible declaration annotations.
    pub fn all(&self) -> impl Iterator<Item = &Annotation<'a>> {
        self.visible.iter().chain(self.invisible.iter())
    }

    /// Visible then invisible type annotations.
    pub fn all_type(&self) -> impl Iterator<Item = &TypeAnnotation<'a>> {
        self.visible_type.iter().chain(self.invisible_type.iter())
    }
}

pub(crate) fn parse_annotations<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
) -> Result<Vec<Annotation<'a>>> {
    let n = r.u2()?;
    (0..n).map(|_| parse_annotation(r, cp, 0)).collect()
}

pub(crate) fn parse_parameter_annotations<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
) -> Result<Vec<Vec<Annotation<'a>>>> {
    let n = r.u1()?;
    (0..n).map(|_| parse_annotations(r, cp)).collect()
}

pub(crate) fn parse_type_annotations<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
) -> Result<Vec<TypeAnnotation<'a>>> {
    let n = r.u2()?;
    (0..n).map(|_| parse_type_annotation(r, cp)).collect()
}

fn parse_annotation<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
    depth: u32,
) -> Result<Annotation<'a>> {
    if depth > MAX_DEPTH {
        return Err(r.error("annotation nesting too deep"));
    }
    let type_descriptor = cp.utf8(r.u2()?)?;
    let n = r.u2()?;
    let mut elements = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let name = cp.utf8(r.u2()?)?;
        let value = parse_element_value(r, cp, depth + 1)?;
        elements.push((name, value));
    }
    Ok(Annotation {
        type_descriptor,
        elements,
    })
}

pub(crate) fn parse_element_value<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
    depth: u32,
) -> Result<ElementValue<'a>> {
    if depth > MAX_DEPTH {
        return Err(r.error("annotation nesting too deep"));
    }
    let tag = r.u1()?;
    Ok(match tag {
        // Narrow types are stored as CONSTANT_Integer and truncated, as the JVM does.
        b'B' => ElementValue::Byte(cp.integer(r.u2()?)? as i8),
        b'C' => ElementValue::Char(cp.integer(r.u2()?)? as u16),
        b'S' => ElementValue::Short(cp.integer(r.u2()?)? as i16),
        b'Z' => ElementValue::Boolean(cp.integer(r.u2()?)? != 0),
        b'I' => ElementValue::Int(cp.integer(r.u2()?)?),
        b'J' | b'F' | b'D' => {
            let index = r.u2()?;
            match (tag, cp.constant(index)?) {
                (b'J', super::Constant::Long(v)) => ElementValue::Long(v),
                (b'F', super::Constant::Float(v)) => ElementValue::Float(v),
                (b'D', super::Constant::Double(v)) => ElementValue::Double(v),
                (_, other) => {
                    return Err(r.error(format!(
                        "element value tag {} with constant {other:?}",
                        tag as char
                    )))
                }
            }
        }
        b's' => ElementValue::String(cp.utf8(r.u2()?)?),
        b'e' => ElementValue::Enum {
            type_descriptor: cp.utf8(r.u2()?)?,
            const_name: cp.utf8(r.u2()?)?,
        },
        b'c' => ElementValue::Class(cp.utf8(r.u2()?)?),
        b'@' => ElementValue::Annotation(parse_annotation(r, cp, depth + 1)?),
        b'[' => {
            let n = r.u2()?;
            let mut values = Vec::with_capacity(n as usize);
            for _ in 0..n {
                values.push(parse_element_value(r, cp, depth + 1)?);
            }
            ElementValue::Array(values)
        }
        _ => return Err(r.error(format!("unknown element value tag {tag:#x}"))),
    })
}

fn parse_type_annotation<'a>(
    r: &mut Reader<'a>,
    cp: &ConstantPool<'a>,
) -> Result<TypeAnnotation<'a>> {
    let target_type = r.u1()?;
    let target = match target_type {
        0x00 | 0x01 => TypeAnnotationTarget::TypeParameter {
            target_type,
            index: r.u1()?,
        },
        0x10 => TypeAnnotationTarget::Supertype { index: r.u2()? },
        0x11 | 0x12 => TypeAnnotationTarget::TypeParameterBound {
            target_type,
            type_parameter: r.u1()?,
            bound: r.u1()?,
        },
        0x13..=0x15 => TypeAnnotationTarget::Empty { target_type },
        0x16 => TypeAnnotationTarget::FormalParameter { index: r.u1()? },
        0x17 => TypeAnnotationTarget::Throws { index: r.u2()? },
        0x40 | 0x41 => {
            let n = r.u2()?;
            let mut table = Vec::with_capacity(n as usize);
            for _ in 0..n {
                table.push(LocalVarTargetEntry {
                    start_pc: r.u2()?,
                    length: r.u2()?,
                    index: r.u2()?,
                });
            }
            TypeAnnotationTarget::LocalVar { target_type, table }
        }
        0x42 => TypeAnnotationTarget::Catch {
            exception_table_index: r.u2()?,
        },
        0x43..=0x46 => TypeAnnotationTarget::Offset {
            target_type,
            offset: r.u2()?,
        },
        0x47..=0x4B => TypeAnnotationTarget::TypeArgument {
            target_type,
            offset: r.u2()?,
            index: r.u1()?,
        },
        _ => return Err(r.error(format!("unknown type annotation target {target_type:#x}"))),
    };
    let path_len = r.u1()?;
    let mut type_path = Vec::with_capacity(path_len as usize);
    for _ in 0..path_len {
        let kind = r.u1()?;
        let arg = r.u1()?;
        type_path.push(match kind {
            0 => TypePathStep::Array,
            1 => TypePathStep::Nested,
            2 => TypePathStep::WildcardBound,
            3 => TypePathStep::TypeArgument(arg),
            _ => return Err(r.error(format!("unknown type path kind {kind}"))),
        });
    }
    let annotation = parse_annotation(r, cp, 0)?;
    Ok(TypeAnnotation {
        target,
        type_path,
        annotation,
    })
}
