//! Java structure model of ktrs (the Rust counterpart of `org.jetbrains.kotlin.load.java.structure`)
//! with its two producers:
//!
//! - [`binary`]: class files, a port of upstream's `impl/classFiles` (`BinaryJavaClass` & co.).
//! - [`source`]: Java sources via an own lexer/parser ([`syntax`]) and a port of upstream's
//!   `java-direct` model and resolution (`compiler/java-direct`).
//!
//! [`JavaModelSession`] finds classes by [`ClassId`](ktrs_sema::name::ClassId) across sources,
//! the classpath and Kotlin sources, building each class's model lazily on first request.

pub mod binary;
pub mod env;
mod error;
pub mod model;
#[doc(hidden)]
pub mod parity;
pub mod render;
mod session;
pub mod source;
pub mod syntax;

pub use env::ClassShape;
pub use error::{Error, Result};
pub use session::{ExternalClassProvider, JavaModelSession, JavaSourceFile};
