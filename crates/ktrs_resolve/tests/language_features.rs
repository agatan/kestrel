//! The language feature tables of ktrs against Kotlin 2.4.21: the vendored `LanguageFeature`
//! enum (third_party/kotlin/core/language.version-settings/.../LanguageVersionSettings.kt) and
//! the facts dumped from the released compiler (crates/ktrs_project/data/, written by
//! `scripts/language_features/dump.sh`). Fails on any drift: a feature ktrs consults that
//! Kotlin 2.4.21 does not have (unless listed in [`KTRS_ONLY`]), another `sinceVersion`, a
//! `sinceApiVersion` ktrs would have to model, another default or latest language version.

use std::collections::BTreeMap;
use std::path::Path;

use ktrs_resolve::checkers::{factory, features};
use ktrs_resolve::java::session::{JavaLanguageFeature, JavaLanguageSettings};
use ktrs_resolve::member_scopes::ScopeLanguageFeature;
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::typesystem::{LanguageFeature, LanguageVersion};

/// Features ktrs consults that Kotlin 2.4.21 does not define, each with the reason it is kept.
const KTRS_ONLY: &[(&str, &str)] = &[];

#[derive(Debug, PartialEq, Eq)]
struct Upstream {
    since: Option<LanguageVersion>,
    since_api: LanguageVersion,
    enabled_in_latest_lv_tests: bool,
    test_only: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Facts {
    features: BTreeMap<String, Upstream>,
    latest_stable: LanguageVersion,
    latest: LanguageVersion,
}

fn version(s: &str) -> LanguageVersion {
    let s = s.trim_start_matches("ApiVersion.").trim_start_matches("KOTLIN_").replace('_', ".");
    let (major, minor) = s.split_once('.').unwrap_or_else(|| panic!("version {s:?}"));
    LanguageVersion { major: major.parse().expect("major"), minor: minor.parse().expect("minor") }
}

fn vendored_source() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../third_party/kotlin/core/language.version-settings/src/org/jetbrains/kotlin/config/LanguageVersionSettings.kt");
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The `LanguageFeature` and `LanguageVersion` enums of the vendored source.
fn vendored() -> Facts {
    let text = vendored_source();
    let start = text.find("enum class LanguageFeature(").expect("LanguageFeature enum");
    let body_start = start + text[start..].find(") {\n").expect("constructor end") + 4;
    let body_end = body_start + text[body_start..].find("\n    ;\n").expect("end of entries");
    let mut features = BTreeMap::new();
    let mut lines = text[body_start..body_end].lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("    ") else { continue };
        let Some(paren) = rest.find('(') else { continue };
        let name = &rest[..paren];
        if !name.starts_with(|c: char| c.is_ascii_uppercase()) || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let mut args = rest[paren + 1..].to_string();
        let close = loop {
            let mut depth = 1;
            let close = args.char_indices().find_map(|(i, c)| {
                depth += match c {
                    '(' => 1,
                    ')' => -1,
                    _ => 0,
                };
                (depth == 0).then_some(i)
            });
            match close {
                Some(i) => break i,
                None => args.push_str(lines.next().unwrap_or_else(|| panic!("{name}: unterminated entry"))),
            }
        };
        let args = &args[..close];
        let mut positional = Vec::new();
        let mut named = BTreeMap::new();
        for arg in args.split(',').map(str::trim).filter(|a| !a.is_empty()) {
            match arg.split_once(" = ") {
                Some((k, v)) => named.insert(k.to_string(), v.to_string()),
                None => {
                    positional.push(arg.to_string());
                    None
                }
            };
        }
        let since = named.get("sinceVersion").or(positional.first()).unwrap_or_else(|| panic!("{name}: no sinceVersion"));
        let since = (since != "null").then(|| version(since));
        let since_api = named
            .get("sinceApiVersion")
            .or(positional.get(1).filter(|a| a.starts_with("ApiVersion.")))
            .map_or(LanguageVersion { major: 1, minor: 0 }, |v| version(v));
        let flag = |k: &str| named.get(k).is_some_and(|v| v == "true");
        let upstream = Upstream { since, since_api, enabled_in_latest_lv_tests: flag("enabledInLatestLVTests"), test_only: flag("testOnly") };
        assert!(features.insert(name.to_string(), upstream).is_none(), "{name} twice");
    }
    let versions_start = text.find("enum class LanguageVersion(").expect("LanguageVersion enum");
    let versions = &text[versions_start..];
    let latest = versions[..versions.find("\n    ;\n").expect("end of versions")]
        .lines()
        .filter_map(|l| l.trim().strip_prefix("KOTLIN_")?.split_once('(').map(|(v, _)| version(v)))
        .last()
        .expect("language versions");
    let latest_stable = versions.lines().find_map(|l| l.trim().strip_prefix("val LATEST_STABLE = ")).map(version).expect("LATEST_STABLE");
    Facts { features, latest_stable, latest }
}

/// The facts dumped from kotlinc 2.4.21 (`feature` and `version` rows).
fn dumped() -> Facts {
    let mut features = BTreeMap::new();
    let (mut latest_stable, mut latest) = (None, None);
    for line in ktrs_project::KOTLINC_LANGUAGE_FEATURES.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        match cols.as_slice() {
            ["feature", name, since, since_api, latest_lv, test_only, _progressive] => {
                let upstream = Upstream {
                    since: (*since != "null").then(|| version(since)),
                    since_api: version(since_api),
                    enabled_in_latest_lv_tests: *latest_lv == "1",
                    test_only: *test_only == "1",
                };
                features.insert(name.to_string(), upstream);
            }
            ["version", "latest_stable", v] => latest_stable = Some(version(v)),
            ["version", "last", v] => latest = Some(version(v)),
            _ => {}
        }
    }
    Facts { features, latest_stable: latest_stable.expect("latest_stable row"), latest: latest.expect("last row") }
}

/// Every `(table, name, sinceVersion)` ktrs consults.
fn ktrs_features() -> Vec<(&'static str, String, Option<LanguageVersion>)> {
    let mut out = Vec::new();
    for f in LanguageFeature::EVERY {
        out.push(("typesystem::LanguageFeature", format!("{f:?}"), f.since_version()));
    }
    for f in features::ALL {
        out.push(("checkers::features", f.name.to_string(), f.since));
    }
    for f in factory::all().iter().filter_map(|f| f.deprecation) {
        out.push(("checkers::factory_table (deprecation)", f.name.to_string(), f.since));
    }
    for f in JavaLanguageFeature::ALL {
        out.push(("java::session::JavaLanguageFeature", f.name().to_string(), f.since_version()));
    }
    let scope = ScopeLanguageFeature::AllowDnnTypeOverridingFlexibleType;
    let since = (0..=9).map(|minor| LanguageVersion { major: 2, minor }).find(|&v| scope.is_enabled(v));
    out.push(("scopes::member::ScopeLanguageFeature", format!("{scope:?}"), since));
    out.sort();
    out.dedup();
    out
}

#[test]
fn vendored_source_matches_the_released_compiler() {
    let (source, compiler) = (vendored(), dumped());
    let names: std::collections::BTreeSet<&String> = source.features.keys().chain(compiler.features.keys()).collect();
    let differences: Vec<String> = names
        .into_iter()
        .filter(|n| source.features.get(*n) != compiler.features.get(*n))
        .map(|n| format!("{n}: source {:?}, kotlinc {:?}", source.features.get(n), compiler.features.get(n)))
        .collect();
    assert!(differences.is_empty(), "third_party/kotlin and crates/ktrs_project/data disagree (re-sync or re-dump):\n{}", differences.join("\n"));
    assert_eq!((source.latest_stable, source.latest), (compiler.latest_stable, compiler.latest));
}

/// Features with a `sinceApiVersion` that ktrs consults all the same: the API version they need
/// is not above the default API version of the language versions that enable them, so they are
/// only wrong under an explicitly lowered `-api-version`.
const API_VERSIONED: &[&str] = &[
    // Since 2.5 with API version 2.4.
    "AllowReturnsResultOfContract",
];

#[test]
fn ktrs_features_match_kotlin_2_4_21() {
    let upstream = vendored();
    let ktrs_only: BTreeMap<&str, &str> = KTRS_ONLY.iter().copied().collect();
    let used_by_kotlinc: std::collections::BTreeSet<&str> =
        ktrs_project::KOTLINC_LANGUAGE_FEATURES.lines().filter_map(|l| l.strip_prefix("uses\t")?.split('\t').next()).collect();
    let mut drift = Vec::new();
    let consulted = ktrs_features();
    for (table, name, since) in &consulted {
        match upstream.features.get(name.as_str()) {
            None if ktrs_only.contains_key(name.as_str()) => {}
            None => drift.push(format!("{table}: {name} does not exist in Kotlin 2.4.21")),
            Some(u) => {
                if u.since != *since {
                    drift.push(format!("{table}: {name} since {since:?}, Kotlin 2.4.21: {:?}", u.since));
                }
                // ktrs does not model the API version: a feature that needs a newer one than 1.0
                // would be enabled under `-api-version` settings where kotlinc disables it.
                if u.since_api != (LanguageVersion { major: 1, minor: 0 }) && !API_VERSIONED.contains(&name.as_str()) {
                    drift.push(format!("{table}: {name} has sinceApiVersion {:?}", u.since_api));
                }
                // A feature no class of the compiler references gates nothing in Kotlin 2.4.21.
                if !used_by_kotlinc.contains(name.as_str()) {
                    drift.push(format!("{table}: {name} is consulted by no class of kotlinc 2.4.21"));
                }
            }
        }
    }
    for (name, _) in KTRS_ONLY {
        if upstream.features.contains_key(*name) {
            drift.push(format!("KTRS_ONLY: {name} exists in Kotlin 2.4.21"));
        }
        if !consulted.iter().any(|(_, n, _)| n == name) {
            drift.push(format!("KTRS_ONLY: {name} is not consulted by ktrs"));
        }
    }
    assert!(drift.is_empty(), "language feature drift against Kotlin 2.4.21:\n{}", drift.join("\n"));
}

/// The `_WARNING`/`_ERROR` factory pairs are `KtDiagnosticFactoryForDeprecation`s of kotlinc
/// 2.4.21 with the same deprecating feature.
#[test]
fn deprecation_factories_match_kotlin_2_4_21() {
    let upstream: BTreeMap<&str, &str> = ktrs_project::KOTLINC_LANGUAGE_FEATURES
        .lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("deprecation\t")?;
            Some(rest.split_once('\t').expect("deprecation row: factory, feature"))
        })
        .collect();
    let mut drift = Vec::new();
    for f in factory::all() {
        let Some(feature) = f.deprecation else { continue };
        let base = f.name.strip_suffix("_WARNING").or(f.name.strip_suffix("_ERROR")).unwrap_or(f.name);
        match upstream.get(base) {
            None => drift.push(format!("{}: no deprecation factory {base} in Kotlin 2.4.21", f.name)),
            Some(&name) if name != feature.name => drift.push(format!("{}: deprecated by {}, Kotlin 2.4.21: {name}", f.name, feature.name)),
            Some(_) => {}
        }
    }
    for base in upstream.keys() {
        if factory::find(&format!("{base}_WARNING")).and_then(|f| f.deprecation).is_none() {
            drift.push(format!("{base}: a deprecation factory of Kotlin 2.4.21 that the table lacks"));
        }
    }
    assert!(drift.is_empty(), "deprecation factory drift against Kotlin 2.4.21:\n{}", drift.join("\n"));
}

#[test]
fn default_and_latest_language_versions_match_kotlin_2_4_21() {
    let upstream = vendored();
    assert_eq!(LanguageVersion::LATEST_STABLE, upstream.latest_stable);
    assert_eq!(LanguageVersion::LATEST, upstream.latest);
    assert_eq!(LanguageVersionSettings::default().language_version, upstream.latest_stable);
    assert_eq!(JavaLanguageSettings::default().language_version, upstream.latest_stable);
    let unset = LanguageVersionSettings::from_project(&ktrs_project::LanguageSettings::default()).expect("settings");
    assert_eq!(unset.language_version, upstream.latest_stable);
}

/// `-X` flags toggle the features kotlinc toggles; `-XXLanguage` wins over them whatever the
/// argument order (`configureLanguageFeatures` applies the internal arguments last).
#[test]
fn compiler_flags_toggle_kotlinc_features() {
    let mut s = ktrs_project::LanguageSettings::default();
    s.language_features.push(("ContextParameters".into(), false));
    s.flag_features.extend(ktrs_project::flag_language_features("-Xcontext-parameters").expect("known flag"));
    s.flag_features.extend(ktrs_project::flag_language_features("-Xannotation-default-target=first-only-warn").expect("known flag"));
    let settings = LanguageVersionSettings::from_project(&s).expect("settings");
    assert!(!settings.supports(LanguageFeature::ContextParameters));
    assert!(features::supports(&settings, features::AnnotationDefaultTargetMigrationWarning));
    assert!(!features::supports(&settings, features::PropertyParamAnnotationDefaultTargetMode));
    assert!(ktrs_project::flag_language_features("-Xno-such-flag").is_none());
}

/// Features are declared in the tables above, not inline at a use site, so that the drift
/// check sees them.
#[test]
fn features_are_declared_in_the_tables() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut offenders = Vec::new();
    let mut stack = vec![src];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") || path.ends_with("checkers/features.rs") || path.ends_with("checkers/factory_table.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            for (i, line) in text.lines().enumerate() {
                if line.contains("Feature { name") || line.contains("explicit_features.get(\"") {
                    offenders.push(format!("{}:{}: {}", path.display(), i + 1, line.trim()));
                }
            }
        }
    }
    assert!(offenders.is_empty(), "declare these features in checkers/features.rs:\n{}", offenders.join("\n"));
}
