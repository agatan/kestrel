//! Resolution: sessions, symbol providers, scopes, header phases, body resolution
//! (port of compiler/fir/resolve + compiler/fir/providers of the Kotlin project).

pub mod diagnostics;
pub mod driver;
pub mod harness;
pub mod library;
pub mod inference;
pub mod phases;
pub mod providers;
pub mod scopes;
pub mod session;
pub mod source_provider;
pub mod type_resolver;
pub mod visibility;
