//! Symbols of binary libraries: a port of compiler/fir/fir-deserialization and the JVM parts of
//! compiler/fir/fir-jvm (`JvmClassFileBasedSymbolProvider`, `JvmBinaryAnnotationDeserializer`,
//! `FirJvmBuiltinsSymbolProvider`) of the Kotlin project.
//!
//! # Provider order (kotlinc, JVM module)
//!
//! `FirAbstractSessionFactory.createSourceSession` + `FirJvmSessionFactory` give a source session
//! the providers, in this order (first class wins, callables are concatenated):
//!
//! 1. the module's Kotlin sources (`FirProviderImpl`), plugin-generated declarations, then
//!    `JavaSymbolProvider` over the module's *Java sources*;
//! 2. the library session's providers: [`JvmLibraryProvider`] (`JvmClassFileBasedSymbolProvider`,
//!    one provider for the whole classpath: each class id resolves to the first class file on the
//!    classpath; a file with Kotlin metadata is deserialized here, a file without it is a Java
//!    class and goes to the binary Java facade *of the same provider* — see
//!    [`JavaClassFinder`]), then [`BuiltinsProvider`] (`FirJvmBuiltinsSymbolProvider`:
//!    `.kotlin_builtins` found on the classpath, then the compiler's bundled fallback);
//! 3. the shared library session: `FirBuiltinSyntheticFunctionInterfaceProvider` (`kotlin.FunctionN`
//!    & co.), `FirCloneableSymbolProvider` (not ported here), [`OptionalAnnotationClassesProvider`].
//!
//! So `kotlin.Unit` (which has a class file in kotlin-stdlib) comes from its class file while
//! `kotlin.Any`, `kotlin.String` or `kotlin.collections.List` (no class files) come from the
//! built-ins, exactly as in kotlinc.
//!
//! # Caching
//!
//! Deserialized classes and package parts are cached process-wide by `(classpath root, JVM
//! internal name, options)`, so sessions whose classpaths resolve a class to the same jar share
//! one symbol. Each provider memoizes its own lookups (class id -> symbol, (package, name) ->
//! callables), which depend on its classpath order.
//!
//! # Deviations
//!
//! - Files that upstream looks up through the classpath while reading one class
//!   (`Outer$Nested`, `$DefaultImpls`, the multifile facade holding constants, `Container`
//!   annotation classes) are read from the same root as the class, which keeps the global cache
//!   sound; compilers always emit them into the same output.
//! - KDoc, version requirements, compiler-plugin metadata, function type kinds
//!   registered by compiler plugins and the serialization plugin's property order are not loaded.
//! - Data without a field in `ktrs_sema::symbols` is kept in [`extras`].

#![allow(clippy::type_complexity)]

mod annotations;
mod builtins;
pub(crate) mod cache;
mod class;
mod consts;
mod contracts;
mod context;
pub mod extras;
mod jvm_annotations;
pub(crate) mod jvm_names;
mod jvm_provider;
mod members;
mod optional_annotations;
pub mod render;
mod types;

use std::fmt;

pub use builtins::BuiltinsProvider;
pub use optional_annotations::OptionalAnnotationClassesProvider;
pub use jvm_provider::{JavaClassFinder, JvmLibraryProvider};

/// Language settings that change what is deserialized (part of every cache key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LibraryOptions {
    /// `-language-version` as (major, minor).
    pub language_version: (u8, u8),
}

impl Default for LibraryOptions {
    /// `LanguageVersion.LATEST_STABLE` of the ported compiler.
    fn default() -> Self {
        LibraryOptions {
            language_version: (2, 5),
        }
    }
}

impl LibraryOptions {
    /// `LanguageFeature.AnnotationsInMetadata` (since 2.4).
    pub fn annotations_in_metadata(self) -> bool {
        self.language_version >= (2, 4)
    }

    /// `LanguageVersion.toMetadataVersion()`.
    pub fn metadata_version(self) -> ktrs_jvm::metadata::MetadataVersion {
        let (major, minor) = self.language_version;
        ktrs_jvm::metadata::MetadataVersion::new(vec![major as i32, minor as i32, 0], false)
    }
}

/// A library file that could not be read or deserialized. The lookup that hit it returns
/// nothing (upstream throws); providers keep every error for reporting (`errors()`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryError {
    /// `root!/path` of the file.
    pub file: String,
    pub message: String,
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

impl std::error::Error for LibraryError {}
