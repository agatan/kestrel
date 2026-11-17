//! Raw binary-dependency layer of ktrs: the faithful-to-the-JVM foundation the Kotlin frontend
//! reads library classes through.
//!
//! - [`zip`]: memory-mapped jar access with lazy inflation and multi-release support.
//! - [`jimage`]: JDK runtime image (`lib/modules`) reader with module/package/exports info.
//! - [`classpath`]: ordered roots (jars, directories, JDK image) with JVM first-wins lookup, lazy and `Sync`.
//! - [`classfile`]: class file parser (annotations, type annotations, generic signatures).
//! - [`metadata`]: `@kotlin.Metadata`, metadata protobufs, `.kotlin_module`, `.kotlin_builtins`.

pub mod classfile;
pub mod classpath;
mod error;
pub mod jimage;
pub mod metadata;
mod name_index;
pub mod scan;
pub mod zip;

pub use classfile::ClassFile;
pub use classpath::{
    Classpath, ClasspathOptions, ModuleFile, Resource, Root, RootCache, RootHandle, RootId, RootKey,
};
pub use error::{Error, Result};
pub use jimage::JImage;
pub use zip::JarArchive;
