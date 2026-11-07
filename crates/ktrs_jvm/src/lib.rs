//! Raw binary-dependency layer of ktrs: jars, classpath lookup, class files, Kotlin metadata.

pub mod classpath;
mod error;
mod name_index;
pub mod zip;

pub use classpath::{Classpath, ClasspathOptions, Resource, Root, RootId};
pub use error::{Error, Result};
pub use zip::JarArchive;
pub mod classfile;
