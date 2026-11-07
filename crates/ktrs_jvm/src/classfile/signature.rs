//! Generic signatures (JVMS 4.7.9.1) and descriptors (JVMS 4.3), parsed into a borrowed AST.
//!
//! Descriptors are the generic-free subset of the signature grammar, so the same parser handles
//! both. Field signatures accept any `JavaTypeSignature` (not only reference types) for
//! robustness against non-javac producers.

use crate::error::{Error, Result};

const MAX_DEPTH: u32 = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BaseType {
    Byte,
    Char,
    Double,
    Float,
    Int,
    Long,
    Short,
    Boolean,
}

impl BaseType {
    pub fn descriptor(self) -> char {
        match self {
            BaseType::Byte => 'B',
            BaseType::Char => 'C',
            BaseType::Double => 'D',
            BaseType::Float => 'F',
            BaseType::Int => 'I',
            BaseType::Long => 'J',
            BaseType::Short => 'S',
            BaseType::Boolean => 'Z',
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JavaType<'s> {
    Base(BaseType),
    Class(ClassTypeSignature<'s>),
    TypeVariable(&'s str),
    Array(Box<JavaType<'s>>),
}

/// `Lpkg/Outer<T>.Inner<U>;`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassTypeSignature<'s> {
    /// `/`-separated package, empty for the default package.
    pub package: &'s str,
    /// Outermost first; a plain descriptor has exactly one segment (which may contain `$`).
    pub segments: Vec<SimpleClassType<'s>>,
}

impl ClassTypeSignature<'_> {
    /// JVM internal name: segments joined with `$` (`java/util/Map$Entry`).
    pub fn internal_name(&self) -> String {
        let mut s = String::new();
        if !self.package.is_empty() {
            s.push_str(self.package);
            s.push('/');
        }
        for (i, seg) in self.segments.iter().enumerate() {
            if i > 0 {
                s.push('$');
            }
            s.push_str(seg.name);
        }
        s
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimpleClassType<'s> {
    pub name: &'s str,
    pub type_arguments: Vec<TypeArgument<'s>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeArgument<'s> {
    /// `*`
    Star,
    Invariant(JavaType<'s>),
    /// `+T`: `? extends T`
    Extends(JavaType<'s>),
    /// `-T`: `? super T`
    Super(JavaType<'s>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeParameter<'s> {
    pub name: &'s str,
    /// Absent when the bound is written `T::Ljava/lang/Comparable;` (interface bounds only).
    pub class_bound: Option<JavaType<'s>>,
    pub interface_bounds: Vec<JavaType<'s>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClassSignature<'s> {
    pub type_parameters: Vec<TypeParameter<'s>>,
    pub superclass: ClassTypeSignature<'s>,
    pub interfaces: Vec<ClassTypeSignature<'s>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MethodSignature<'s> {
    pub type_parameters: Vec<TypeParameter<'s>>,
    pub parameters: Vec<JavaType<'s>>,
    /// `None` for `V`.
    pub return_type: Option<JavaType<'s>>,
    /// Class types or type variables.
    pub throws: Vec<JavaType<'s>>,
}

pub fn parse_class_signature(s: &str) -> Result<ClassSignature<'_>> {
    let mut p = Parser { s, pos: 0 };
    let type_parameters = p.type_parameters()?;
    let superclass = p.class_type(0)?;
    let mut interfaces = Vec::new();
    while !p.at_end() {
        interfaces.push(p.class_type(0)?);
    }
    Ok(ClassSignature {
        type_parameters,
        superclass,
        interfaces,
    })
}

/// Parses a method signature or a method descriptor.
pub fn parse_method_signature(s: &str) -> Result<MethodSignature<'_>> {
    let mut p = Parser { s, pos: 0 };
    let type_parameters = p.type_parameters()?;
    p.expect(b'(')?;
    let mut parameters = Vec::new();
    while p.peek()? != b')' {
        parameters.push(p.java_type(0)?);
    }
    p.pos += 1;
    let return_type = if p.peek()? == b'V' {
        p.pos += 1;
        None
    } else {
        Some(p.java_type(0)?)
    };
    let mut throws = Vec::new();
    while !p.at_end() {
        p.expect(b'^')?;
        throws.push(match p.peek()? {
            b'T' => p.java_type(0)?,
            _ => JavaType::Class(p.class_type(0)?),
        });
    }
    Ok(MethodSignature {
        type_parameters,
        parameters,
        return_type,
        throws,
    })
}

/// Parses a field signature or a field descriptor.
pub fn parse_field_signature(s: &str) -> Result<JavaType<'_>> {
    let mut p = Parser { s, pos: 0 };
    let t = p.java_type(0)?;
    if !p.at_end() {
        return Err(p.error("trailing characters"));
    }
    Ok(t)
}

pub fn parse_method_descriptor(s: &str) -> Result<MethodSignature<'_>> {
    parse_method_signature(s)
}

pub fn parse_field_descriptor(s: &str) -> Result<JavaType<'_>> {
    parse_field_signature(s)
}

struct Parser<'s> {
    s: &'s str,
    pos: usize,
}

impl<'s> Parser<'s> {
    fn error(&self, reason: &'static str) -> Error {
        Error::MalformedSignature {
            signature: self.s.to_string(),
            position: self.pos,
            reason,
        }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.s.len()
    }

    fn peek(&self) -> Result<u8> {
        self.s
            .as_bytes()
            .get(self.pos)
            .copied()
            .ok_or_else(|| self.error("unexpected end"))
    }

    fn expect(&mut self, c: u8) -> Result<()> {
        if self.peek()? != c {
            return Err(self.error("unexpected character"));
        }
        self.pos += 1;
        Ok(())
    }

    /// Identifier: any characters except `. ; [ / < > :` (all ASCII, so slicing is char-safe).
    fn identifier(&mut self) -> Result<&'s str> {
        let start = self.pos;
        let bytes = self.s.as_bytes();
        while self.pos < bytes.len()
            && !matches!(
                bytes[self.pos],
                b'.' | b';' | b'[' | b'/' | b'<' | b'>' | b':'
            )
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(self.error("empty identifier"));
        }
        Ok(&self.s[start..self.pos])
    }

    fn type_parameters(&mut self) -> Result<Vec<TypeParameter<'s>>> {
        let mut out = Vec::new();
        if self.at_end() || self.peek()? != b'<' {
            return Ok(out);
        }
        self.pos += 1;
        loop {
            let name = self.identifier()?;
            self.expect(b':')?;
            let class_bound = match self.peek()? {
                b':' | b'>' => None,
                _ => Some(self.java_type(0)?),
            };
            let mut interface_bounds = Vec::new();
            while self.peek()? == b':' {
                self.pos += 1;
                interface_bounds.push(self.java_type(0)?);
            }
            out.push(TypeParameter {
                name,
                class_bound,
                interface_bounds,
            });
            if self.peek()? == b'>' {
                self.pos += 1;
                return Ok(out);
            }
        }
    }

    fn java_type(&mut self, depth: u32) -> Result<JavaType<'s>> {
        if depth > MAX_DEPTH {
            return Err(self.error("nesting too deep"));
        }
        let c = self.peek()?;
        let base = match c {
            b'B' => Some(BaseType::Byte),
            b'C' => Some(BaseType::Char),
            b'D' => Some(BaseType::Double),
            b'F' => Some(BaseType::Float),
            b'I' => Some(BaseType::Int),
            b'J' => Some(BaseType::Long),
            b'S' => Some(BaseType::Short),
            b'Z' => Some(BaseType::Boolean),
            _ => None,
        };
        if let Some(b) = base {
            self.pos += 1;
            return Ok(JavaType::Base(b));
        }
        match c {
            b'L' => Ok(JavaType::Class(self.class_type(depth)?)),
            b'T' => {
                self.pos += 1;
                let name = self.identifier()?;
                self.expect(b';')?;
                Ok(JavaType::TypeVariable(name))
            }
            b'[' => {
                self.pos += 1;
                Ok(JavaType::Array(Box::new(self.java_type(depth + 1)?)))
            }
            _ => Err(self.error("expected a type")),
        }
    }

    fn class_type(&mut self, depth: u32) -> Result<ClassTypeSignature<'s>> {
        if depth > MAX_DEPTH {
            return Err(self.error("nesting too deep"));
        }
        self.expect(b'L')?;
        let start = self.pos;
        let mut package_end = start;
        let mut name = self.identifier()?;
        while self.peek()? == b'/' {
            package_end = self.pos;
            self.pos += 1;
            name = self.identifier()?;
        }
        let package = &self.s[start..package_end];
        let mut segments = vec![SimpleClassType {
            name,
            type_arguments: self.type_arguments(depth)?,
        }];
        loop {
            match self.peek()? {
                b';' => {
                    self.pos += 1;
                    return Ok(ClassTypeSignature { package, segments });
                }
                b'.' => {
                    self.pos += 1;
                    let name = self.identifier()?;
                    segments.push(SimpleClassType {
                        name,
                        type_arguments: self.type_arguments(depth)?,
                    });
                }
                _ => return Err(self.error("expected ';' or '.'")),
            }
        }
    }

    fn type_arguments(&mut self, depth: u32) -> Result<Vec<TypeArgument<'s>>> {
        let mut out = Vec::new();
        if self.peek()? != b'<' {
            return Ok(out);
        }
        self.pos += 1;
        loop {
            let arg = match self.peek()? {
                b'*' => {
                    self.pos += 1;
                    TypeArgument::Star
                }
                b'+' => {
                    self.pos += 1;
                    TypeArgument::Extends(self.java_type(depth + 1)?)
                }
                b'-' => {
                    self.pos += 1;
                    TypeArgument::Super(self.java_type(depth + 1)?)
                }
                _ => TypeArgument::Invariant(self.java_type(depth + 1)?),
            };
            out.push(arg);
            if self.peek()? == b'>' {
                self.pos += 1;
                return Ok(out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_signature() {
        let s = "<K:Ljava/lang/Object;V::Ljava/lang/Comparable<-TV;>;>Ljava/util/AbstractMap<TK;TV;>;Ljava/util/Map<TK;TV;>;Ljava/io/Serializable;";
        let sig = parse_class_signature(s).unwrap();
        assert_eq!(sig.type_parameters.len(), 2);
        assert_eq!(sig.type_parameters[0].name, "K");
        assert!(sig.type_parameters[1].class_bound.is_none());
        assert_eq!(sig.type_parameters[1].interface_bounds.len(), 1);
        assert_eq!(sig.superclass.internal_name(), "java/util/AbstractMap");
        assert_eq!(sig.interfaces.len(), 2);
        assert_eq!(
            sig.superclass.segments[0].type_arguments[0],
            TypeArgument::Invariant(JavaType::TypeVariable("K"))
        );
    }

    #[test]
    fn inner_class_suffix_and_wildcards() {
        let t = parse_field_signature("Lcom/x/Outer<TT;>.Inner<*+Ljava/lang/Number;>;").unwrap();
        let JavaType::Class(c) = t else { panic!() };
        assert_eq!(c.package, "com/x");
        assert_eq!(c.segments.len(), 2);
        assert_eq!(c.segments[1].type_arguments[0], TypeArgument::Star);
        assert!(matches!(
            c.segments[1].type_arguments[1],
            TypeArgument::Extends(_)
        ));
        assert_eq!(c.internal_name(), "com/x/Outer$Inner");
        let JavaType::Class(d) = parse_field_signature("LTop;").unwrap() else {
            panic!()
        };
        assert_eq!(d.package, "");
        assert_eq!(d.internal_name(), "Top");
    }

    #[test]
    fn method_signature() {
        let m = parse_method_signature(
            "<T:Ljava/lang/Exception;>([[ITT;Ljava/util/List<+TT;>;)V^TT;^Ljava/io/IOException;",
        )
        .unwrap();
        assert_eq!(m.parameters.len(), 3);
        assert!(m.return_type.is_none());
        assert_eq!(m.throws.len(), 2);
        let d = parse_method_descriptor("(JLjava/lang/String;)[Ljava/lang/Object;").unwrap();
        assert_eq!(
            d.parameters,
            [
                JavaType::Base(BaseType::Long),
                parse_field_descriptor("Ljava/lang/String;").unwrap()
            ]
        );
        assert!(matches!(d.return_type, Some(JavaType::Array(_))));
    }

    #[test]
    fn malformed_does_not_panic() {
        for s in [
            "", "L", "Ljava/", "(", "(I", "<T>V", "<T:>", "Lx<>;", "Q", "Lx;;", "[", "(I)V^", "TT",
            "<T::>V",
        ] {
            assert!(
                parse_field_signature(s).is_err() || parse_method_signature(s).is_err(),
                "{s}"
            );
        }
        let deep = "[".repeat(10_000) + "I";
        assert!(parse_field_signature(&deep).is_err());
    }
}
