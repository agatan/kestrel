//! Diagnostic factories (`KtDiagnosticFactoryN`): name, default severity and positioning
//! strategy of every FIR diagnostic, and the effective severity under the CLI warning settings.
//!
//! Port of compiler/frontend.common/src/org/jetbrains/kotlin/diagnostics/KtDiagnosticFactory.kt
//! (`getEffectiveSeverity`) and compiler/fir/checkers/checkers.common/src/org/jetbrains/kotlin/fir/
//! analysis/checkers/config/FirSuppressedDiagnosticsCheckers.kt from the Kotlin project
//! (Copyright 2010-2026 JetBrains s.r.o. and Kotlin Programming Language contributors, Apache
//! License 2.0). Modified: translated to Rust; the factory list itself is the generated
//! [`super::factory_table`].

use rustc_hash::FxHashMap;

use ktrs_project::{LanguageSettings, WarningLevel};

use crate::diagnostics::Severity;

use super::positioning::Strategy;

/// `Severity` of a factory definition (`FIXED_WARNING` only exists as an effective severity).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FactorySeverity {
    Error,
    Warning,
    Info,
}

/// A diagnostic factory of `FirErrors` / `FirJvmErrors`.
#[derive(Debug)]
pub struct Factory {
    pub name: &'static str,
    pub severity: FactorySeverity,
    pub positioning: Strategy,
    /// Number of parameters.
    pub arity: u8,
    /// For the `_WARNING` / `_ERROR` halves of a `KtDiagnosticFactoryForDeprecation`: the
    /// feature that turns the warning into the error.
    pub deprecation: Option<DeprecationFeature>,
}

/// `KtDiagnosticFactoryForDeprecation.deprecatingFeature`.
#[derive(Debug, Clone, Copy)]
pub struct DeprecationFeature {
    pub name: &'static str,
    pub since: Option<ktrs_sema::typesystem::LanguageVersion>,
}

/// `KtDiagnosticFactoryForDeprecation.chooseFactory`: `NAME_ERROR` when the deprecating
/// feature is enabled, else `NAME_WARNING`.
pub fn choose_deprecation_factory(base: &str, language: &crate::session::LanguageVersionSettings) -> &'static Factory {
    let warning = factory(&format!("{base}_WARNING"));
    let Some(feature) = warning.deprecation else { panic!("{base} is not a deprecation factory") };
    let enabled = match language.explicit_features.get(feature.name) {
        Some(on) => *on,
        None => feature.since.is_some_and(|v| v <= language.language_version),
    };
    if enabled {
        factory(&format!("{base}_ERROR"))
    } else {
        warning
    }
}

/// The factory named `name`. Panics for unknown names: checkers only use names of the
/// generated table, so an unknown name is a programming error.
pub fn factory(name: &str) -> &'static Factory {
    match find(name) {
        Some(f) => f,
        None => panic!("unknown diagnostic factory {name}"),
    }
}

/// All factories, sorted by name.
pub fn all() -> &'static [Factory] {
    super::factory_table::FACTORIES
}

/// The factory named `name`, if it exists.
pub fn find(name: &str) -> Option<&'static Factory> {
    let all = super::factory_table::FACTORIES;
    all.binary_search_by(|f| f.name.cmp(name)).ok().map(|i| &all[i])
}

/// Warning-related compiler arguments: `-Xwarning-level`, `-Werror`, `-nowarn`,
/// `-Xdont-warn-on-error-suppression`.
#[derive(Clone, Debug, Default)]
pub struct DiagnosticSettings {
    /// `AnalysisFlags.warningLevels`.
    pub warning_levels: FxHashMap<String, WarningLevel>,
    /// `-Werror`: compilation fails when a (non-fixed) warning is reported.
    pub all_warnings_as_errors: bool,
    /// `-nowarn`: warnings are not reported.
    pub suppress_warnings: bool,
    /// `-Xreport-all-warnings`: warnings are reported although the compilation has errors
    /// (`GroupingMessageCollector.flush`).
    pub report_all_warnings: bool,
    /// `AnalysisFlags.dontWarnOnErrorSuppression`.
    pub dont_warn_on_error_suppression: bool,
    /// `-opt-in=fq.Name` (`AnalysisFlags.optIn`).
    pub opt_in: Vec<String>,
    /// (major, minor, patch) of the Kotlin compiler the project builds with, for checker and
    /// reporting behaviour that changed between compiler releases without a language feature;
    /// `None`: the ported one.
    pub compiler_version: Option<(u32, u32, u32)>,
}

/// The compiler release ktrs ports (`DiagnosticSettings::compiler_version` `None`).
pub const PORTED_COMPILER: (u32, u32, u32) = (2, 4, 21);

thread_local! {
    /// Set when a checker decision on this thread depended on the diagnostic settings (an
    /// answer that differs from the one of `DiagnosticSettings::default()`).
    static SETTINGS_DEPENDENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Records that the current checker run took a settings-dependent branch.
pub(crate) fn mark_settings_dependent() {
    SETTINGS_DEPENDENT.with(|c| c.set(true));
}

/// Runs `f` and returns whether it took a settings-dependent branch on this thread.
pub(crate) fn observe_settings_dependence<R>(f: impl FnOnce() -> R) -> (R, bool) {
    let before = SETTINGS_DEPENDENT.with(|c| c.replace(false));
    let r = f();
    let dependent = SETTINGS_DEPENDENT.with(|c| c.replace(before));
    if dependent {
        mark_settings_dependent();
    }
    (r, dependent)
}

impl Factory {
    /// The severity without `-Xwarning-level` settings.
    pub fn default_severity(&self) -> Severity {
        match self.severity {
            FactorySeverity::Error => Severity::Error,
            // INFO diagnostics are not rendered by the CLI; they never reach this point
            // because no ported checker reports one.
            FactorySeverity::Warning | FactorySeverity::Info => Severity::Warning,
        }
    }
}

impl DiagnosticSettings {
    pub fn from_project(s: &LanguageSettings) -> DiagnosticSettings {
        DiagnosticSettings {
            warning_levels: s.warning_levels.clone(),
            all_warnings_as_errors: s.all_warnings_as_errors,
            suppress_warnings: s.suppress_warnings,
            report_all_warnings: s.report_all_warnings,
            dont_warn_on_error_suppression: false,
            opt_in: s.opt_in.clone(),
            compiler_version: s.compiler_version.as_deref().and_then(|v| {
                let mut parts = v.split(|c: char| !c.is_ascii_digit()).filter_map(|p| p.parse().ok());
                Some((parts.next()?, parts.next()?, parts.next().unwrap_or(0)))
            }),
        }
    }

    /// Whether the project's compiler is older than `major.minor`.
    pub fn compiler_before(&self, major: u32, minor: u32) -> bool {
        self.compiler_before_release(major, minor, 0)
    }

    /// Whether the project's compiler is older than `major.minor.patch`.
    pub fn compiler_before_release(&self, major: u32, minor: u32, patch: u32) -> bool {
        let release = (major, minor, patch);
        let before = self.compiler_version.unwrap_or(PORTED_COMPILER) < release;
        if before != (PORTED_COMPILER < release) {
            mark_settings_dependent();
        }
        before
    }

    /// The positioning strategy of `factory` in the project's compiler when it differs from the
    /// ported one (`FirErrors` of that release; checked against v2.3.21, v2.4.0, v2.4.20).
    pub fn positioning_override(&self, factory: &str) -> Option<crate::diagnostics::Positioning> {
        use crate::checkers::positioning::Strategy as S;
        use crate::diagnostics::Positioning as P;
        Some(match factory {
            "NO_VALUE_FOR_PARAMETER" if self.compiler_before_release(2, 4, 20) => P::Strategy(S::ValueArguments),
            "NONE_APPLICABLE" if self.compiler_before_release(2, 4, 20) => P::ReferenceByQualified,
            "CONTEXT_PARAMETERS_WITH_BACKING_FIELD" if self.compiler_before(2, 4) => P::Strategy(S::Default),
            "EXPLICIT_TYPE_ARGUMENTS_IN_PROPERTY_ACCESS" if self.compiler_before(2, 4) => P::ReferencedNameByQualified,
            "ASSIGNMENT_TYPE_MISMATCH" if self.compiler_before(2, 5) => P::Strategy(S::Operator),
            // The strategy itself changed: `VARIABLE_INITIALIZER` marks the `=` before 2.5.
            "INITIALIZER_TYPE_MISMATCH" | "FIELD_INITIALIZER_TYPE_MISMATCH" if self.compiler_before(2, 5) => P::EqOrLastChild,
            _ => return None,
        })
    }

    /// The range `d` is reported at by the project's compiler (`positioning_override` applied,
    /// on the light tree kotlinc's CLI reports on); `None` when its positioning strategy finds no
    /// valid range.
    pub fn range(&self, d: &crate::diagnostics::Diagnostic, tree: &ktrs_syntax::SyntaxTree) -> Option<(u32, u32)> {
        self.range_in(d, tree, crate::diagnostics::TreeView::LightTree)
    }

    /// [`DiagnosticSettings::range`] on the given view of the tree ([`TreeView::Psi`]: as the
    /// diagnostic tests of that compiler release see it).
    ///
    /// [`TreeView::Psi`]: crate::diagnostics::TreeView::Psi
    pub fn range_in(&self, d: &crate::diagnostics::Diagnostic, tree: &ktrs_syntax::SyntaxTree, view: crate::diagnostics::TreeView) -> Option<(u32, u32)> {
        match self.positioning_override(d.factory) {
            Some(positioning) => crate::diagnostics::Diagnostic { positioning, ..d.clone() }.range_in(tree, view),
            None => d.range_in(tree, view),
        }
    }

    /// `AbstractKtDiagnosticFactory.getEffectiveSeverity`: `None` when the diagnostic is
    /// disabled.
    pub fn effective_severity(&self, f: &Factory) -> Option<Severity> {
        match self.warning_levels.get(f.name) {
            Some(WarningLevel::Error) => Some(Severity::Error),
            Some(WarningLevel::Warning) => Some(Severity::FixedWarning),
            Some(WarningLevel::Disabled) => None,
            None => Some(f.default_severity()),
        }
    }

    /// Whether the CLI prints a diagnostic of this effective severity (`-nowarn`).
    pub fn is_reported(&self, severity: Severity) -> bool {
        !(self.suppress_warnings && matches!(severity, Severity::Warning | Severity::FixedWarning))
    }

    /// Whether a reported diagnostic of this severity fails the compilation (`-Werror` turns
    /// regular warnings into failures; fixed warnings never fail).
    pub fn fails_compilation(&self, severity: Severity) -> bool {
        match severity {
            Severity::Error => true,
            Severity::Warning => self.all_warnings_as_errors,
            Severity::FixedWarning => false,
        }
    }

    /// `FirSuppressedDiagnosticsCheckers`: problems with `-Xwarning-level` names, as
    /// (`CliFrontendDiagnostics` factory, message), sorted by name for determinism.
    pub fn check_settings(&self) -> Vec<(&'static str, String)> {
        let mut names: Vec<&String> = self.warning_levels.keys().collect();
        names.sort();
        let mut out = Vec::new();
        for name in names {
            match find(name) {
                None => out.push(("MISSING_DIAGNOSTIC_NAME", format!("Warning with name \"{name}\" does not exist"))),
                Some(f) if f.severity == FactorySeverity::Error => out.push((
                    "ERROR_SEVERITY_CHANGED",
                    format!("Diagnostic \"{name}\" is an error. Changing the severity of errors is prohibited"),
                )),
                Some(_) => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted_and_complete() {
        let all = super::super::factory_table::FACTORIES;
        assert!(all.windows(2).all(|w| w[0].name < w[1].name), "factory table must be sorted");
        let useless_cast = factory("USELESS_CAST");
        assert_eq!(useless_cast.severity, FactorySeverity::Warning);
        assert_eq!(useless_cast.positioning, Strategy::AsType);
        assert_eq!(factory("UNSAFE_CALL").positioning, Strategy::DotByQualified);
        // Deprecation factories expand to a warning and an error factory.
        assert_eq!(factory("NESTED_CLASS_NOT_ALLOWED_IN_LOCAL_WARNING").severity, FactorySeverity::Warning);
        assert_eq!(factory("NESTED_CLASS_NOT_ALLOWED_IN_LOCAL_ERROR").severity, FactorySeverity::Error);
        // JVM factories are included.
        assert!(find("JVM_STATIC_NOT_IN_OBJECT_OR_COMPANION").is_some());
    }

    #[test]
    fn warning_levels() {
        let mut s = DiagnosticSettings::default();
        s.warning_levels.insert("USELESS_CAST".into(), WarningLevel::Error);
        s.warning_levels.insert("REDUNDANT_NULLABLE".into(), WarningLevel::Warning);
        s.warning_levels.insert("USELESS_ELVIS".into(), WarningLevel::Disabled);
        s.warning_levels.insert("UNSAFE_CALL".into(), WarningLevel::Warning);
        s.warning_levels.insert("NO_SUCH_THING".into(), WarningLevel::Error);
        assert_eq!(s.effective_severity(factory("USELESS_CAST")), Some(Severity::Error));
        assert_eq!(s.effective_severity(factory("REDUNDANT_NULLABLE")), Some(Severity::FixedWarning));
        assert_eq!(s.effective_severity(factory("USELESS_ELVIS")), None);
        assert_eq!(s.effective_severity(factory("SENSELESS_COMPARISON")), Some(Severity::Warning));
        assert_eq!(
            s.check_settings(),
            vec![
                ("MISSING_DIAGNOSTIC_NAME", "Warning with name \"NO_SUCH_THING\" does not exist".to_string()),
                ("ERROR_SEVERITY_CHANGED", "Diagnostic \"UNSAFE_CALL\" is an error. Changing the severity of errors is prohibited".to_string()),
            ]
        );
        s.all_warnings_as_errors = true;
        assert!(s.fails_compilation(Severity::Warning));
        assert!(!s.fails_compilation(Severity::FixedWarning));
        s.suppress_warnings = true;
        assert!(!s.is_reported(Severity::Warning));
        assert!(s.is_reported(Severity::Error));
    }
}
