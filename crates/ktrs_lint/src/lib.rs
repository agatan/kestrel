//! Lint engine: detekt/ktlint compatible configuration, suppression and reporting, with
//! syntax-level and type-aware rules.

pub mod config;
pub mod default_config;
pub mod engine;
pub mod glob;
pub mod line_index;
pub mod psi;
pub mod report;
pub mod rule;
pub mod rules;
pub mod suppress;

pub use config::Config;
pub use engine::{Engine, Issue, Severity};
pub use rule::{Edit, FileContext, Finding, Rule, RuleMeta, RuleProvider};
