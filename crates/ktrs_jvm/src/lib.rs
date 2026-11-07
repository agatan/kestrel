//! Raw binary-dependency layer of ktrs: the faithful-to-the-JVM foundation the Kotlin frontend
//! reads library classes through.
//!
//! - [`zip`]: memory-mapped jar access with lazy inflation and multi-release support.
//! - [`classpath`]: ordered roots (jars, directories) with JVM first-wins lookup, lazy and `Sync`.
//! - [`classfile`]: class file parser (annotations, type annotations, generic signatures).
//! - [`metadata`]: `@kotlin.Metadata`, metadata protobufs, `.kotlin_module`, `.kotlin_builtins`.

pub mod classfile;
pub mod classpath;
mod error;
pub mod metadata;
mod name_index;
pub mod scan;
pub mod zip;

pub use classfile::ClassFile;
pub use classpath::{
    Classpath, ClasspathOptions, Resource, Root, RootCache, RootHandle, RootId, RootKey,
};
pub use error::{Error, Result};
pub use zip::JarArchive;
