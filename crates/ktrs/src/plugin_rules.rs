//! detekt plugins (`detektPlugins(...)` jars) whose rules ktrs does not run.
//!
//! ktrs cannot load JVM rule sets. Their rules have to be ported as custom rules
//! (`ktrs-rules.yml`); a rule that is active in the configuration but not provided by ktrs would
//! otherwise silently report nothing. This module lists such rules so that `ktrs check` warns.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use ktrs_jvm::{ClassFile, JarArchive};
use rustc_hash::FxHashMap;

const RULE_SET_PROVIDER_SERVICES: [&str; 2] = ["META-INF/services/dev.detekt.api.RuleSetProvider", "META-INF/services/io.gitlab.arturbosch.detekt.api.RuleSetProvider"];
const RULE_BASE_CLASSES: [&str; 2] = ["dev/detekt/api/Rule", "io/gitlab/arturbosch/detekt/api/Rule"];
const ACC_ABSTRACT: u16 = 0x0400;

/// A third-party detekt plugin: its concrete rule classes and its bundled default config.
pub struct PluginRules {
    pub jar: PathBuf,
    /// Simple class names, which detekt uses as rule ids (`Rule.ruleName` default).
    pub rules: BTreeSet<String>,
    /// `config/config.yml` of the plugin (detekt merges it below the user configuration).
    pub default_config: ktrs_lint::Config,
}

/// Reads `jar` if it provides detekt rule sets and is not part of detekt itself (whose rules
/// ktrs implements natively). Returns `None` for other jars.
pub fn read_plugin(jar: &Path) -> Result<Option<PluginRules>, String> {
    // detekt's own rule artifacts (`detekt-rules-*`, `detekt-formatting`), implemented natively.
    if jar.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("detekt-rules-") || n.starts_with("detekt-formatting")) {
        return Ok(None);
    }
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", jar.display());
    let archive = JarArchive::open(jar, ktrs_jvm::zip::DEFAULT_RELEASE).map_err(|e| err(&e))?;
    let mut provides = false;
    for s in RULE_SET_PROVIDER_SERVICES {
        provides |= archive.read(s).map_err(|e| err(&e))?.is_some();
    }
    if !provides {
        return Ok(None);
    }
    // this class -> (super class, abstract)
    let mut classes: FxHashMap<String, (Option<String>, bool)> = FxHashMap::default();
    for f in archive.files() {
        if !f.name.ends_with(".class") {
            continue;
        }
        let bytes = archive.read_file(f).map_err(|e| err(&e))?;
        let class = ClassFile::parse(&bytes).map_err(|e| err(&format!("{}: {e}", f.name)))?;
        classes.insert(class.this_class.to_string(), (class.super_class.map(|s| s.to_string()), class.access_flags & ACC_ABSTRACT != 0));
    }
    let is_rule = |name: &str| {
        let mut cur = classes.get(name).and_then(|(s, _)| s.clone());
        while let Some(s) = cur {
            if RULE_BASE_CLASSES.contains(&s.as_str()) {
                return true;
            }
            cur = classes.get(&s).and_then(|(s, _)| s.clone());
        }
        false
    };
    let rules = classes
        .iter()
        .filter(|(name, (_, is_abstract))| !is_abstract && is_rule(name))
        .map(|(name, _)| name.rsplit(['/', '$']).next().expect("class name").to_string())
        .collect();
    let default_config = match archive.read("config/config.yml").map_err(|e| err(&e))? {
        Some(bytes) => {
            let text = std::str::from_utf8(&bytes).map_err(|e| err(&format!("config/config.yml: {e}")))?;
            ktrs_lint::Config::from_yaml_str(text).map_err(|e| err(&format!("config/config.yml: {e}")))?
        }
        None => ktrs_lint::Config::empty(),
    };
    Ok(Some(PluginRules { jar: jar.to_path_buf(), rules, default_config }))
}

/// The rules of `plugin` that are active under `config` (with the plugin's default config
/// below it) but not in `implemented`.
pub fn unimplemented_active_rules(plugin: &PluginRules, config: &ktrs_lint::Config, implemented: &BTreeSet<String>) -> BTreeSet<String> {
    let effective = config.with_fallback(&plugin.default_config);
    let rule_sets = effective.keys();
    plugin
        .rules
        .iter()
        .filter(|r| !implemented.contains(*r))
        .filter(|r| {
            // detekt rules are inactive unless their config (or the plugin's default) says so.
            rule_sets.iter().any(|rs| {
                let set = effective.sub(rs);
                set.has(r) && set.bool_or("active", true) && set.sub(r).bool_or("active", false)
            })
        })
        .cloned()
        .collect()
}

/// Prints one warning per plugin jar.
pub fn warn(missing: &BTreeMap<PathBuf, BTreeSet<String>>) {
    for (jar, rules) in missing {
        if rules.is_empty() {
            continue;
        }
        let name = jar.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| jar.display().to_string());
        let list = rules.iter().map(String::as_str).collect::<Vec<_>>().join(", ");
        eprintln!(
            "warning: detekt plugin {name}: {} active rules are not implemented by ktrs and are not checked: {list} (port them as custom rules in ktrs-rules.yml, or deactivate them in ktrs.yml)",
            rules.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin(default_config: &str) -> PluginRules {
        PluginRules {
            jar: PathBuf::from("rules.jar"),
            rules: ["Ported", "Missing", "Inactive", "OffByUser"].into_iter().map(String::from).collect(),
            default_config: ktrs_lint::Config::from_yaml_str(default_config).unwrap(),
        }
    }

    #[test]
    fn active_rules_without_a_ktrs_implementation_are_listed() {
        let p = plugin("acme:\n  active: true\n  Ported:\n    active: true\n  Missing:\n    active: true\n  Inactive:\n    active: false\n  OffByUser:\n    active: true\n");
        let user = ktrs_lint::Config::from_yaml_str("acme:\n  OffByUser:\n    active: false\n").unwrap();
        let implemented = ["Ported".to_string()].into_iter().collect();
        let missing: Vec<_> = unimplemented_active_rules(&p, &user, &implemented).into_iter().collect();
        assert_eq!(missing, ["Missing"]);
    }

    #[test]
    fn a_deactivated_rule_set_lists_nothing() {
        let p = plugin("acme:\n  active: true\n  Missing:\n    active: true\n");
        let user = ktrs_lint::Config::from_yaml_str("acme:\n  active: false\n").unwrap();
        assert!(unimplemented_active_rules(&p, &user, &BTreeSet::new()).is_empty());
    }
}
