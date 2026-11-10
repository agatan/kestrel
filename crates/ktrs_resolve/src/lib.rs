//! Resolution: sessions, symbol providers, scopes, header phases, body resolution
//! (port of compiler/fir/resolve + compiler/fir/providers of the Kotlin project).

pub mod body;
pub mod calls;
pub mod checkers;
pub mod contracts;
pub mod diagnostics;
pub mod dfa;
pub mod driver;
pub mod harness;
pub mod library;
pub mod inference;
pub mod java;
pub mod phases;
pub mod plugins;
pub mod providers;
/// Member scopes (`scopes/member`), wired at the crate root so that the classifier scopes
/// module (`scopes/mod.rs`) and the member scopes evolve independently.
#[path = "scopes/member/mod.rs"]
pub mod member_scopes;
pub mod operator_checks;
/// The STATUS phase (`phases/status.rs`), wired at the crate root like `member_scopes`.
#[path = "phases/status.rs"]
pub mod status_phase;
pub mod scopes;
/// The lint rules' semantic model over resolved files.
pub mod semantic;
pub mod session;
pub mod source_provider;
pub mod tower_data;
pub mod type_resolver;
pub mod visibility;
pub mod headers;
