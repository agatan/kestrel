//! Lint engine: detekt/ktlint compatible configuration, suppression and reporting, with
//! syntax-level and type-aware rules.

pub mod config;
pub mod custom;
pub mod default_config;
pub mod detekt1;
pub mod engine;
pub mod glob;
pub mod line_index;
pub mod psi;
pub mod report;
pub mod rule;
pub mod rules;
pub mod signature;
pub mod script;
pub mod suppress;

pub use config::Config;
/// The rule-facing semantic model (re-export of `ktrs_semantic`).
pub use ktrs_semantic as semantic;
pub use engine::{Engine, Issue, Severity};
pub use rule::{Edit, FileContext, Finding, Rule, RuleMeta, RuleProvider};
