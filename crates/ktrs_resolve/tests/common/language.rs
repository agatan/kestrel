//! Language settings of the upstream diagnostic test runners, shared by the body and checker
//! conformance suites: the configuration modeled (latest language version or the stable default)
//! and `// LANGUAGE: +A -B` directives applied on top of it.

use std::collections::BTreeMap;
use std::path::Path;

use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::typesystem::LanguageFeature;

/// The test configuration modeled: the latest-language-version runners or the default runners.
#[derive(Clone, Copy, PartialEq)]
pub enum Configuration {
    #[allow(dead_code)] // constructed by the body suite only
    LatestLv,
    Stable,
}

pub struct UpstreamFeature {
    /// `sinceVersion` (major, minor), `None` for features enabled only explicitly.
    since: Option<(u8, u8)>,
    enabled_in_latest_lv_tests: bool,
}

/// `LanguageVersion.LATEST_STABLE` of the vendored test data's compiler.
pub const LATEST_STABLE: (u8, u8) = (2, 4);

impl UpstreamFeature {
    fn enabled_by_default(&self, config: Configuration) -> bool {
        match config {
            // Every version is at most the latest one.
            Configuration::LatestLv => self.since.is_some() || self.enabled_in_latest_lv_tests,
            Configuration::Stable => self.since.is_some_and(|v| v <= LATEST_STABLE),
        }
    }
}

/// `LanguageFeature` entries of the Kotlin checkout
/// (core/language.version-settings/.../LanguageVersionSettings.kt) by name.
pub fn upstream_features(repo: &Path) -> BTreeMap<String, UpstreamFeature> {
    let path = repo.join(
        "core/language.version-settings/src/org/jetbrains/kotlin/config/LanguageVersionSettings.kt",
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let start = text
        .find("enum class LanguageFeature(")
        .expect("LanguageFeature enum");
    let end = start
        + text[start..]
            .find("enum class LanguageVersion(")
            .expect("LanguageVersion enum");
    let mut out = BTreeMap::new();
    for line in text[start..end].lines() {
        let Some(rest) = line.strip_prefix("    ") else {
            continue;
        };
        let Some(paren) = rest.find('(') else {
            continue;
        };
        let name = &rest[..paren];
        if !name.starts_with(|c: char| c.is_ascii_uppercase())
            || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            continue;
        }
        let args = &rest[paren + 1..];
        let since = args
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches("sinceVersion = ");
        let version = since.strip_prefix("KOTLIN_").map(|v| {
            let (major, minor) = v.split_once('_').unwrap_or_else(|| panic!("{name}: sinceVersion {since:?}"));
            (major.parse().expect("major version"), minor.parse().expect("minor version"))
        });
        assert!(
            version.is_some() || since == "null",
            "{name}: unexpected sinceVersion {since:?}"
        );
        out.insert(
            name.to_string(),
            UpstreamFeature {
                since: version,
                enabled_in_latest_lv_tests: args.contains("enabledInLatestLVTests = true"),
            },
        );
    }
    out
}

/// The language settings of a configuration before any directive. Latest LV: the latest
/// language version (`LanguageVersion.entries.last()`) with the `enabledInLatestLVTests`
/// features (tests whose expectations differ there have a `.latestLV.kt` variant,
/// `LATEST_LV_DIFFERENCE`). Stable: `LanguageVersion.LATEST_STABLE`.
pub fn base_settings(config: Configuration, features: &BTreeMap<String, UpstreamFeature>) -> LanguageVersionSettings {
    match config {
        Configuration::LatestLv => LanguageVersionSettings {
            language_version: ktrs_sema::typesystem::LanguageVersion::LATEST,
            explicit_features: features
                .iter()
                .filter(|(_, f)| f.enabled_in_latest_lv_tests)
                .map(|(name, _)| (name.clone(), true))
                .collect(),
            ..LanguageVersionSettings::default()
        },
        Configuration::Stable => LanguageVersionSettings {
            language_version: ktrs_sema::typesystem::LanguageVersion { major: LATEST_STABLE.0, minor: LATEST_STABLE.1 },
            ..LanguageVersionSettings::default()
        },
    }
}

/// Experimental features (`sinceVersion = null`) that [`LanguageFeature`] names, because a
/// checker asks for them, but whose resolution ktrs does not implement: a test that turns one on
/// cannot be reproduced. ContextSensitiveResolutionUsingExpectedType resolves a bare name
/// against the expected type; EagerLambdaAnalysis analyses lambdas during overload resolution;
/// ExplicitContextArguments passes context arguments by name.
const UNIMPLEMENTED_FEATURES: &[&str] = &["ContextSensitiveResolutionUsingExpectedType", "EagerLambdaAnalysis", "ExplicitContextArguments"];

/// Applies `// LANGUAGE: +A -B` on top of `settings`. A toggle that changes the state of a
/// feature ktrs does not model (not a [`LanguageFeature`]) cannot be reproduced: `Err`.
pub fn apply_language_directive(
    settings: &mut LanguageVersionSettings,
    directive: &str,
    features: &BTreeMap<String, UpstreamFeature>,
    config: Configuration,
) -> Result<(), &'static str> {
    for token in directive
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
    {
        let (on, name) = match token.split_at(1) {
            ("+", n) => (true, n),
            ("-", n) => (false, n),
            _ => return Err("malformed LANGUAGE directive"),
        };
        let Some(f) = features.get(name) else {
            return Err("unknown language feature");
        };
        let default = f.enabled_by_default(config);
        if on != default
            && (!LanguageFeature::ALL
                .iter()
                .any(|f| format!("{f:?}") == name)
                || UNIMPLEMENTED_FEATURES.contains(&name))
        {
            return Err("unmodeled language feature");
        }
        settings.explicit_features.insert(name.to_string(), on);
    }
    Ok(())
}

/// The settings of a test: [`base_settings`] with every `LANGUAGE` directive and `PROGRESSIVE_MODE` applied, and the
/// feature of `LANGUAGE_FEATURE_TOGGLED: F` enabled (`LanguageVersionSettingsBuilder`: the base
/// file runs with `F` on; its `.disabled.kt` variant, not scored, holds the expectations with `F`
/// off).
pub fn case_settings(
    directives: &[(String, String)],
    config: Configuration,
    features: &BTreeMap<String, UpstreamFeature>,
) -> Result<LanguageVersionSettings, &'static str> {
    let mut settings = base_settings(config, features);
    for (d, v) in directives {
        match d.as_str() {
            "LANGUAGE" => apply_language_directive(&mut settings, v, features, config)?,
            "LANGUAGE_FEATURE_TOGGLED" => apply_language_directive(&mut settings, &format!("+{}", v.trim()), features, config)?,
            // `-progressive`: the features kotlinc 2.4.21 toggles for it, as `ktrs check` applies
            // them from the compiler arguments (features ktrs does not model are recorded too).
            "PROGRESSIVE_MODE" => {
                let toggles = ktrs_project::flag_language_features("-progressive").expect("the kotlinc feature dump has a -progressive row");
                settings.explicit_features.extend(toggles);
            }
            _ => {}
        }
    }
    Ok(settings)
}
