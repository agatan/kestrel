//! Port of `compiler/frontend.common.jvm/src/org/jetbrains/kotlin/load/java/structure/impl/classFiles/BinaryClassSignatureParser.kt`
//! from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language
//! contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Upstream builds lazily-resolved `PlainJava*Type`s directly. Here parsing produces [`RawType`]s
//! (names not yet resolved) and [`super::context::ResolutionContext`] resolves them, so that
//! resolution can happen once the whole class file (type parameters, `InnerClasses`) is known —
//! exactly the state upstream's lazy resolution observes. The grammar handling (lenient spaces,
//! `.Inner` argument groups appended outer-last, `.`/`=` variance markers) follows upstream rather
//! than JVMS, since that is what decides which class files kotlinc accepts.

use crate::error::{Error, Result};
use crate::model::PrimitiveType;

/// A type from a signature or descriptor with names still unresolved.
#[derive(Clone, Debug, PartialEq)]
pub enum RawType {
    /// `internal_name` uses `$` for nesting (`a/b/Outer$Inner`); `arguments` are the argument
    /// groups innermost first, flattened.
    Class {
        internal_name: String,
        arguments: Vec<RawType>,
    },
    TypeVariable(String),
    /// `None` is `V`.
    Primitive(Option<PrimitiveType>),
    Array(Box<RawType>),
    Wildcard {
        bound: Option<Box<RawType>>,
        is_extends: bool,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RawTypeParameter {
    pub name: String,
    /// Only class/type-variable references (`parseClassifierRefSignature`).
    pub bounds: Vec<RawType>,
    /// `T::Ljava/lang/Comparable;`: all bounds are interfaces.
    pub has_implicit_object_class_bound: bool,
}

pub struct SignatureReader<'s> {
    s: &'s [u8],
    text: &'s str,
    pos: usize,
}

const MAX_DEPTH: u32 = 256;

impl<'s> SignatureReader<'s> {
    pub fn new(text: &'s str) -> Self {
        SignatureReader {
            s: text.as_bytes(),
            text,
            pos: 0,
        }
    }

    /// `CharacterIterator.current()`; `None` is `DONE`.
    pub fn current(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    pub fn next(&mut self) {
        if self.pos < self.s.len() {
            self.pos += 1;
        }
    }

    fn error(&self, reason: &'static str) -> Error {
        Error::MalformedSignature {
            signature: self.text.to_string(),
            reason,
        }
    }

    pub fn parse_type_parameters_declaration(&mut self) -> Result<Vec<RawTypeParameter>> {
        if self.current() != Some(b'<') {
            return Ok(Vec::new());
        }
        let mut type_parameters = Vec::new();
        self.next();
        while self.current() != Some(b'>') {
            if self.current().is_none() {
                return Err(self.error("unterminated type parameters"));
            }
            type_parameters.push(self.parse_type_parameter()?);
        }
        self.next();
        Ok(type_parameters)
    }

    fn parse_type_parameter(&mut self) -> Result<RawTypeParameter> {
        let start = self.pos;
        while !matches!(self.current(), Some(b':') | None) {
            self.next();
        }
        if self.current().is_none() {
            return Err(self.error("type parameter without bound"));
        }
        let name = self.text[start..self.pos].to_string();
        let mut bounds = Vec::new();
        let mut has_implicit_object_class_bound = false;
        while self.current() == Some(b':') {
            self.next();
            // '::' means that the implicit object bound is between ':'
            if self.current() == Some(b':') {
                has_implicit_object_class_bound = true;
                continue;
            }
            match self.parse_classifier_ref_signature(0)? {
                Some(bound) => bounds.push(bound),
                None => continue,
            }
        }
        Ok(RawTypeParameter {
            name,
            bounds,
            has_implicit_object_class_bound,
        })
    }

    /// `parseClassifierRefSignature`: `None` when not at a class or type variable reference.
    pub fn parse_classifier_ref_signature(&mut self, depth: u32) -> Result<Option<RawType>> {
        match self.current() {
            Some(b'L') => Ok(Some(self.parse_parameterized_class_ref_signature(depth)?)),
            Some(b'T') => Ok(Some(self.parse_type_variable_ref_signature()?)),
            _ => Ok(None),
        }
    }

    fn parse_type_variable_ref_signature(&mut self) -> Result<RawType> {
        self.next();
        let start = self.pos;
        while !matches!(self.current(), Some(b';') | Some(b'>') | None) {
            self.next();
        }
        if self.current().is_none() {
            return Err(self.error("unterminated type variable"));
        }
        let name = self.text[start..self.pos].to_string();
        if self.current() == Some(b';') {
            self.next();
        }
        Ok(RawType::TypeVariable(name))
    }

    fn parse_parameterized_class_ref_signature(&mut self, depth: u32) -> Result<RawType> {
        if depth > MAX_DEPTH {
            return Err(self.error("nesting too deep"));
        }
        let mut canonical_name = String::new();
        let mut argument_groups: Vec<Vec<RawType>> = Vec::new();
        self.next();
        while !matches!(self.current(), Some(b';') | None) {
            let c = self.s[self.pos];
            if c == b'<' {
                let mut group = Vec::new();
                self.next();
                loop {
                    group.push(self.parse_class_or_type_variable_element(depth + 1)?);
                    if self.current() == Some(b'>') {
                        break;
                    }
                }
                argument_groups.push(group);
            } else if c != b' ' {
                // Push the whole UTF-8 sequence starting here (identifiers may be non-ASCII).
                let ch_len = utf8_len(c);
                let end = (self.pos + ch_len).min(self.s.len());
                canonical_name.push_str(
                    self.text
                        .get(self.pos..end)
                        .ok_or_else(|| self.error("invalid UTF-8 boundary"))?,
                );
                self.pos = end - 1;
            }
            self.next();
        }
        if self.current().is_none() {
            return Err(self.error("unterminated class type"));
        }
        self.next();
        let internal_name = canonical_name.replace('.', "$");
        let arguments = argument_groups.into_iter().rev().flatten().collect();
        Ok(RawType::Class {
            internal_name,
            arguments,
        })
    }

    fn parse_class_or_type_variable_element(&mut self, depth: u32) -> Result<RawType> {
        let variance = self.parse_variance();
        if variance == Variance::Star {
            return Ok(RawType::Wildcard {
                bound: None,
                is_extends: true,
            });
        }
        let ty = self.parse_type_string(depth)?;
        Ok(match variance {
            Variance::Invariant => ty,
            v => RawType::Wildcard {
                bound: Some(Box::new(ty)),
                is_extends: v == Variance::Plus,
            },
        })
    }

    fn parse_variance(&mut self) -> Variance {
        let (variance, advance) = match self.current() {
            Some(b'+') => (Variance::Plus, true),
            Some(b'-') => (Variance::Minus, true),
            Some(b'*') => (Variance::Star, true),
            Some(b'.') | Some(b'=') => (Variance::Invariant, true),
            _ => (Variance::Invariant, false),
        };
        if advance {
            self.next();
        }
        variance
    }

    pub fn parse_type_string(&mut self, depth: u32) -> Result<RawType> {
        if depth > MAX_DEPTH {
            return Err(self.error("nesting too deep"));
        }
        let mut dimensions = 0;
        while self.current() == Some(b'[') {
            dimensions += 1;
            self.next();
        }
        let mut ty = self
            .parse_type_without_variance_and_array(depth)?
            .ok_or_else(|| self.error("expected a type"))?;
        for _ in 0..dimensions {
            ty = RawType::Array(Box::new(ty));
        }
        Ok(ty)
    }

    fn parse_type_without_variance_and_array(&mut self, depth: u32) -> Result<Option<RawType>> {
        let primitive = |p| Some(RawType::Primitive(p));
        let ty = match self.current() {
            Some(b'L') => return Ok(Some(self.parse_parameterized_class_ref_signature(depth)?)),
            Some(b'T') => return Ok(Some(self.parse_type_variable_ref_signature()?)),
            Some(b'B') => primitive(Some(PrimitiveType::Byte)),
            Some(b'C') => primitive(Some(PrimitiveType::Char)),
            Some(b'D') => primitive(Some(PrimitiveType::Double)),
            Some(b'F') => primitive(Some(PrimitiveType::Float)),
            Some(b'I') => primitive(Some(PrimitiveType::Int)),
            Some(b'J') => primitive(Some(PrimitiveType::Long)),
            Some(b'Z') => primitive(Some(PrimitiveType::Boolean)),
            Some(b'S') => primitive(Some(PrimitiveType::Short)),
            Some(b'V') => primitive(None),
            _ => return Ok(None),
        };
        self.next();
        Ok(ty)
    }
}

fn utf8_len(first: u8) -> usize {
    match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variance {
    Plus,
    Minus,
    Star,
    Invariant,
}

/// `parseTypeString(StringCharacterIterator(signature ?: desc))` for field types and record
/// components.
pub fn parse_field_type(signature: &str) -> Result<RawType> {
    SignatureReader::new(signature).parse_type_string(0)
}

/// Method info from a signature (`BinaryJavaMethodBase.parseMethodSignature`) or a descriptor
/// (`parseMethodDescription`; descriptors have no type parameters).
pub struct RawMethodSignature {
    pub type_parameters: Vec<RawTypeParameter>,
    pub parameters: Vec<RawType>,
    pub return_type: RawType,
}

pub fn parse_method_signature(signature: &str) -> Result<RawMethodSignature> {
    let mut r = SignatureReader::new(signature);
    let type_parameters = r.parse_type_parameters_declaration()?;
    if r.current() != Some(b'(') {
        return Err(r.error("expected '('"));
    }
    r.next();
    let mut parameters = Vec::new();
    while !matches!(r.current(), Some(b')') | None) {
        parameters.push(r.parse_type_string(0)?);
    }
    if r.current() != Some(b')') {
        return Err(r.error("expected ')'"));
    }
    r.next();
    let return_type = r.parse_type_string(0)?;
    Ok(RawMethodSignature {
        type_parameters,
        parameters,
        return_type,
    })
}

pub struct RawClassSignature {
    pub type_parameters: Vec<RawTypeParameter>,
    pub supertypes: Vec<RawType>,
}

/// `BinaryJavaClass.parseClassSignature`.
pub fn parse_class_signature(signature: &str) -> Result<RawClassSignature> {
    let mut r = SignatureReader::new(signature);
    let type_parameters = r.parse_type_parameters_declaration()?;
    let mut supertypes = Vec::new();
    supertypes.extend(r.parse_classifier_ref_signature(0)?);
    while r.current().is_some() {
        match r.parse_classifier_ref_signature(0)? {
            Some(t) => supertypes.push(t),
            // Upstream would loop forever here; a malformed signature is an error.
            None => return Err(r.error("expected a supertype")),
        }
    }
    Ok(RawClassSignature {
        type_parameters,
        supertypes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, arguments: Vec<RawType>) -> RawType {
        RawType::Class {
            internal_name: name.into(),
            arguments,
        }
    }

    #[test]
    fn inner_class_argument_groups_are_innermost_first() {
        let t = parse_field_type("Lcom/x/Outer<TT;>.Inner<*+Ljava/lang/Number;>;").unwrap();
        assert_eq!(
            t,
            class(
                "com/x/Outer$Inner",
                vec![
                    RawType::Wildcard {
                        bound: None,
                        is_extends: true
                    },
                    RawType::Wildcard {
                        bound: Some(Box::new(class("java/lang/Number", vec![]))),
                        is_extends: true
                    },
                    RawType::TypeVariable("T".into()),
                ]
            )
        );
    }

    #[test]
    fn type_parameters_and_implicit_object_bound() {
        let s = parse_class_signature("<K:Ljava/lang/Object;V::Ljava/lang/Comparable<-TV;>;>Ljava/lang/Object;Ljava/util/Map<TK;TV;>;").unwrap();
        assert_eq!(s.type_parameters.len(), 2);
        assert!(!s.type_parameters[0].has_implicit_object_class_bound);
        assert!(s.type_parameters[1].has_implicit_object_class_bound);
        assert_eq!(s.type_parameters[1].bounds.len(), 1);
        assert_eq!(s.supertypes.len(), 2);
    }

    #[test]
    fn method_signature_ignores_throws() {
        let m = parse_method_signature("<T:Ljava/lang/Exception;>([[ITT;)V^TT;").unwrap();
        assert_eq!(m.parameters.len(), 2);
        assert_eq!(m.return_type, RawType::Primitive(None));
    }

    #[test]
    fn malformed_is_error() {
        for s in ["", "L", "Ljava/", "<T", "(I", "Lx<", "Lx<I"] {
            assert!(
                parse_field_type(s).is_err() || parse_method_signature(s).is_err(),
                "{s}"
            );
        }
        assert!(parse_class_signature("Ljava/lang/Object;I").is_err());
        let deep = "[".repeat(10) + &"Lx<".repeat(1000);
        assert!(parse_field_type(&deep).is_err());
    }
}
