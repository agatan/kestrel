//! Resolution: sessions, symbol providers, scopes, header phases, body resolution
//! (port of compiler/fir/resolve + compiler/fir/providers of the Kotlin project).

pub mod driver;
pub mod library;
pub mod inference;
pub mod java;
pub mod providers;
pub mod source_provider;
