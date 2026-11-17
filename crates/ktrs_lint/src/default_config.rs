//! detekt's default configuration and the `buildUponDefaultConfig` layering.
//!
//! detekt (2.0, `RuleDescriptor.kt`) runs a rule only when its id is a key of the rule set's
//! config and that entry has `active: true` (`isActiveOrDefault(false)`); rule sets are
//! active unless `active: false`. Default values for rule properties and path filters
//! (`excludes`, e.g. MagicNumber's test-source excludes) therefore come from
//! `default-detekt-config.yml`, which we embed unmodified (`default_config.yml`).
//!
//! Effective configuration, mirroring `ProcessingSpecSettingsBridge.workaroundConfiguration`:
//! - no user config: the default config;
//! - user config with `buildUponDefaultConfig`: `CompositeConfig(user, default)`;
//! - user config without it: the user config alone. Since our engine falls back to
//!   `RuleMeta::active_by_default` for rules without an `active` key, we add a lowest layer
//!   with `active: false` for every provider so that unlisted rules stay off like in detekt.
//!
//! Providers that are not part of detekt's core default config (e.g. the ktlint wrapper,
//! whose defaults detekt loads from the plugin's own `config/config.yml`) get a synthesized
//! default entry `{active: <active_by_default>}` so they behave the same in all modes.

use std::sync::LazyLock;

use yaml_rust2::yaml::Hash;
use yaml_rust2::{Yaml, YamlEmitter};

use crate::config::Config;
use crate::rule::RuleProvider;

/// `default-detekt-config.yml` of detekt 2.0.0-alpha.6.
pub const DEFAULT_CONFIG_YAML: &str = include_str!("default_config.yml");

static DETEKT_DEFAULT: LazyLock<Config> = LazyLock::new(|| {
    let core = Config::from_yaml_str(DEFAULT_CONFIG_YAML).expect("embedded default_config.yml is valid YAML");
    // detekt loads the default config of every rule set provider on the classpath; the ktlint
    // wrapper contributes its own (`ktlint:` with `autoCorrect: true` etc.).
    let ktlint = Config::from_yaml_str(KTLINT_WRAPPER_CONFIG_YAML).expect("embedded ktlint_wrapper_config.yml is valid YAML");
    core.with_fallback(&ktlint)
});

const KTLINT_WRAPPER_CONFIG_YAML: &str = include_str!("ktlint_wrapper_config.yml");

/// detekt's core default configuration.
pub fn detekt_default_config() -> &'static Config {
    &DETEKT_DEFAULT
}

/// Default configuration for `providers`: detekt's defaults plus `active` entries for
/// providers that detekt's default config does not list.
pub fn default_config(providers: &[RuleProvider]) -> Config {
    with_missing_providers(detekt_default_config(), providers)
}

/// `base` plus `active` entries for the providers it does not list.
pub(crate) fn with_missing_providers(base: &Config, providers: &[RuleProvider]) -> Config {
    let missing: Vec<&RuleProvider> = providers.iter().filter(|p| !base.sub(p.meta.rule_set).has(p.meta.id)).collect();
    if missing.is_empty() {
        return base.clone();
    }
    base.with_fallback(&active_layer(missing.into_iter(), |p| p.meta.active_by_default))
}

/// Effective configuration (see module docs).
pub fn effective_config(user: Option<Config>, build_upon_default_config: bool, providers: &[RuleProvider]) -> Config {
    match user {
        None => default_config(providers),
        Some(u) if build_upon_default_config => u.with_fallback(&default_config(providers)),
        Some(u) => u.with_fallback(&active_layer(providers.iter(), |_| false)),
    }
}

/// `{rule_set: {RuleId: {active: f(p)}}}` for the given providers.
pub(crate) fn active_layer<'a>(providers: impl Iterator<Item = &'a RuleProvider>, active: impl Fn(&RuleProvider) -> bool) -> Config {
    let mut root = Hash::new();
    for p in providers {
        let set = root.entry(Yaml::String(p.meta.rule_set.to_owned())).or_insert_with(|| Yaml::Hash(Hash::new()));
        let Yaml::Hash(set) = set else { unreachable!("rule set entries are created as mappings") };
        let mut rule = Hash::new();
        rule.insert(Yaml::String("active".to_owned()), Yaml::Boolean(active(p)));
        set.insert(Yaml::String(p.meta.id.to_owned()), Yaml::Hash(rule));
    }
    config_from_yaml(&Yaml::Hash(root))
}

/// Build a [`Config`] from a YAML value (via its textual form, the only public constructor).
pub(crate) fn config_from_yaml(doc: &Yaml) -> Config {
    let mut text = String::new();
    YamlEmitter::new(&mut text).dump(doc).expect("emitting YAML into a String cannot fail");
    Config::from_yaml_str(&text).expect("emitted YAML is valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules;

    /// Every built-in detekt rule's `active_by_default` agrees with the default config, and
    /// every detekt rule listed in the default config that we port is registered.
    #[test]
    fn detekt_rule_metadata_matches_default_config() {
        let base = detekt_default_config();
        for p in rules::detekt::providers() {
            let rc = base.sub(p.meta.rule_set).sub(p.meta.id);
            assert!(base.sub(p.meta.rule_set).has(p.meta.id), "{}/{} missing from default config", p.meta.rule_set, p.meta.id);
            assert_eq!(rc.bool_or("active", !p.meta.active_by_default), p.meta.active_by_default, "{}/{}", p.meta.rule_set, p.meta.id);
        }
    }

    #[test]
    fn layering() {
        let providers = rules::all();
        let user = Config::from_yaml_str("style:\n  MagicNumber:\n    ignoreNumbers: ['1']\n").unwrap();
        let c = effective_config(Some(user.clone()), true, &providers);
        let mn = c.sub("style").sub("MagicNumber");
        assert!(mn.bool_or("active", false));
        assert_eq!(mn.str_list_or("ignoreNumbers", &[]), vec!["1"]);
        assert!(!mn.str_list_or("excludes", &[]).is_empty());

        let c = effective_config(Some(user), false, &providers);
        let mn = c.sub("style").sub("MagicNumber");
        if providers.iter().any(|p| p.meta.id == "MagicNumber") {
            assert!(!mn.bool_or("active", true));
        }
        assert!(mn.str_list_or("excludes", &[]).is_empty());
    }
}
