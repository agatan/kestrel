//! Port of `FirDeserializationContext` (compiler/fir/fir-deserialization/src/org/jetbrains/kotlin/
//! fir/deserialization/FirMemberDeserializer.kt) from the Kotlin project (Copyright 2010-2026
//! JetBrains s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust; the session/module data is replaced by [`Env`], name lookups go through a
//! per-deserialization cache ([`Names`]).

use std::borrow::Cow;
use std::cell::RefCell;
use std::fmt;

use rustc_hash::FxHashMap;

use ktrs_jvm::metadata::{NameResolver, TypeTable};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::Origin;
use ktrs_sema::types::TypeParamId;

use super::annotations::AnnotationDeserializer;
use super::consts::ConstDeserializer;
use super::types::{FlexibleTypeFactory, TypeDeserializer};

/// A failure while turning metadata into symbols (malformed protobuf references, missing
/// required types, ...). Upstream throws; here it fails the class / package part being loaded and
/// is reported by the provider (`LibraryError`).
#[derive(Debug, Clone)]
pub(crate) struct DeserializeError(pub(crate) String);

impl fmt::Display for DeserializeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<ktrs_jvm::Error> for DeserializeError {
    fn from(e: ktrs_jvm::Error) -> Self {
        DeserializeError(e.to_string())
    }
}

pub(crate) type DResult<T> = Result<T, DeserializeError>;

pub(crate) fn fail<T>(msg: impl Into<String>) -> DResult<T> {
    Err(DeserializeError(msg.into()))
}

/// What upstream reads from the session while deserializing (the declaration origin).
pub(crate) struct Env {
    pub(crate) origin: Origin,
}

/// A `NameResolver` with memoized `getName` / `getClassId` (both intern).
pub(crate) struct Names<'a> {
    nr: &'a (dyn NameResolver + Sync),
    names: RefCell<FxHashMap<i32, Name>>,
    class_ids: RefCell<FxHashMap<i32, ClassId>>,
}

impl<'a> Names<'a> {
    pub(crate) fn new(nr: &'a (dyn NameResolver + Sync)) -> Names<'a> {
        Names {
            nr,
            names: RefCell::default(),
            class_ids: RefCell::default(),
        }
    }

    pub(crate) fn string(&self, index: i32) -> DResult<Cow<'a, str>> {
        Ok(self.nr.string(index)?)
    }

    /// `getName`.
    pub(crate) fn name(&self, index: i32) -> DResult<Name> {
        if let Some(&n) = self.names.borrow().get(&index) {
            return Ok(n);
        }
        let n = Name::new(&self.nr.string(index)?);
        self.names.borrow_mut().insert(index, n);
        Ok(n)
    }

    /// `getQualifiedClassName`.
    pub(crate) fn qualified_class_name(&self, index: i32) -> DResult<Cow<'a, str>> {
        Ok(self.nr.qualified_class_name(index)?)
    }

    /// `getClassId`.
    pub(crate) fn class_id(&self, index: i32) -> DResult<ClassId> {
        if let Some(&c) = self.class_ids.borrow().get(&index) {
            return Ok(c);
        }
        let s = self.nr.qualified_class_name(index)?;
        let local = self.nr.is_local_class_name(index)?;
        if s.is_empty() || s.ends_with('/') {
            return fail(format!("empty class name at index {index}"));
        }
        let c = ClassId::from_string_with_local(&s, local);
        self.class_ids.borrow_mut().insert(index, c);
        Ok(c)
    }
}

/// `FirDeserializationContext`.
pub(crate) struct Context<'a> {
    pub(crate) env: &'a Env,
    pub(crate) names: &'a Names<'a>,
    pub(crate) table: &'a TypeTable,
    pub(crate) package: FqName,
    pub(crate) relative_class_name: Option<FqName>,
    pub(crate) types: TypeDeserializer<'a>,
    pub(crate) annotations: &'a dyn AnnotationDeserializer,
    pub(crate) consts: &'a dyn ConstDeserializer,
    pub(crate) outer_type_parameters: Vec<TypeParamId>,
}

impl<'a> Context<'a> {
    /// `createRootContext` (`createForPackage` / `createForClass`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn root(
        env: &'a Env,
        names: &'a Names<'a>,
        table: &'a TypeTable,
        annotations: &'a dyn AnnotationDeserializer,
        flexible: FlexibleTypeFactory,
        consts: &'a dyn ConstDeserializer,
        package: FqName,
        relative_class_name: Option<FqName>,
        type_parameter_protos: &[ktrs_jvm::metadata::proto::TypeParameter],
    ) -> DResult<Context<'a>> {
        Ok(Context {
            env,
            names,
            table,
            package,
            relative_class_name,
            types: TypeDeserializer::new(
                names,
                table,
                annotations,
                flexible,
                type_parameter_protos,
                None,
            )?,
            annotations,
            consts,
            outer_type_parameters: Vec::new(),
        })
    }

    /// `allTypeParameters`: own type parameters, then the captured outer ones.
    pub(crate) fn all_type_parameters(&self) -> Vec<TypeParamId> {
        let mut v: Vec<TypeParamId> = self.types.own_type_parameters().collect();
        v.extend_from_slice(&self.outer_type_parameters);
        v
    }

    /// `childContext`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn child<'b>(
        &'b self,
        type_parameter_protos: &[ktrs_jvm::metadata::proto::TypeParameter],
        names: &'b Names<'b>,
        table: &'b TypeTable,
        relative_class_name: Option<FqName>,
        annotations: &'b dyn AnnotationDeserializer,
        consts: &'b dyn ConstDeserializer,
        captures_type_parameters: bool,
    ) -> DResult<Context<'b>> {
        Ok(Context {
            env: self.env,
            names,
            table,
            package: self.package,
            relative_class_name,
            types: TypeDeserializer::new(
                names,
                table,
                annotations,
                self.types.flexible,
                type_parameter_protos,
                Some(&self.types),
            )?,
            annotations,
            consts,
            outer_type_parameters: if captures_type_parameters {
                self.all_type_parameters()
            } else {
                Vec::new()
            },
        })
    }

    /// `childContext(typeParameterProtos, containingDeclarationSymbol)` with everything else
    /// inherited (callables).
    pub(crate) fn child_for_callable<'b>(
        &'b self,
        type_parameter_protos: &[ktrs_jvm::metadata::proto::TypeParameter],
    ) -> DResult<Context<'b>> {
        self.child(
            type_parameter_protos,
            self.names,
            self.table,
            self.relative_class_name,
            self.annotations,
            self.consts,
            true,
        )
    }

    /// `ClassId(packageFqName, relativeClassName)` of the containing class.
    pub(crate) fn class_id(&self) -> Option<ClassId> {
        self.relative_class_name
            .map(|r| ClassId::new(self.package, r, false))
    }
}
