//! Helpers shared by the detekt rule ports: config value conversions as done by detekt's
//! `config(...)` delegates (detekt-api ConfigProperty.kt, ValuesWithReason.kt; Copyright detekt
//! contributors, Apache License 2.0; modified: translated to Rust) and Java-compatible regexes.

use yaml_rust2::Yaml;

use crate::config::Config;
use crate::rule::RuleMeta;

/// Invalid configuration is a hard error in detekt (`InvalidConfigurationError`); rule
/// construction cannot return errors, so we abort with a message naming the rule and key.
#[track_caller]
pub fn invalid_config(meta: &RuleMeta, key: &str, msg: impl std::fmt::Display) -> ! {
    panic!("invalid configuration for {}>{}>{}: {msg}", meta.rule_set, meta.id, key)
}

/// detekt `ValueWithReason`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValueWithReason {
    pub value: String,
    pub reason: Option<String>,
}

/// `config(valuesWithReason(...))`: a list of strings and/or `{value, reason}` maps.
pub fn values_with_reason(meta: &RuleMeta, config: &Config, key: &str, default: &[(&str, Option<&str>)]) -> Vec<ValueWithReason> {
    let Some(raw) = config.yaml(key) else {
        return default.iter().map(|(v, r)| ValueWithReason { value: (*v).to_owned(), reason: r.map(str::to_owned) }).collect();
    };
    let Yaml::Array(items) = raw else {
        invalid_config(meta, key, "only lists of strings and/or maps with keys 'value' and 'reason' are supported")
    };
    items
        .iter()
        .map(|it| match it {
            Yaml::String(s) => ValueWithReason { value: s.clone(), reason: None },
            Yaml::Hash(h) => {
                let value = match h.get(&Yaml::String("value".to_owned())) {
                    Some(Yaml::String(v)) => v.clone(),
                    _ => invalid_config(meta, key, format!("entry without string 'value': {it:?}")),
                };
                let reason = match h.get(&Yaml::String("reason".to_owned())) {
                    Some(Yaml::String(r)) => Some(r.clone()),
                    None | Some(Yaml::Null) => None,
                    Some(other) => invalid_config(meta, key, format!("'reason' must be a string, got {other:?}")),
                };
                ValueWithReason { value, reason }
            }
            other => invalid_config(meta, key, format!("only strings or {{value, reason}} maps are supported, got {other:?}")),
        })
        .collect()
}

/// A `kotlin.text.Regex` (Java regex syntax incl. lookaround and back references).
#[derive(Clone, Debug)]
pub struct JavaRegex {
    /// Unanchored, for `containsMatchIn` / `find`.
    find: fancy_regex::Regex,
    /// Anchored at both ends, for `matches`.
    full: fancy_regex::Regex,
}

impl JavaRegex {
    /// Compiled once per pattern and process: every engine (one per detekt task group) builds
    /// the same rules' regexes.
    pub fn new(pattern: &str) -> Result<JavaRegex, fancy_regex::Error> {
        static COMPILED: std::sync::LazyLock<std::sync::Mutex<rustc_hash::FxHashMap<String, JavaRegex>>> = std::sync::LazyLock::new(Default::default);
        if let Some(r) = COMPILED.lock().expect("regex cache lock").get(pattern) {
            return Ok(r.clone());
        }
        let r = JavaRegex { find: fancy_regex::Regex::new(pattern)?, full: fancy_regex::Regex::new(&format!(r"\A(?:{pattern})\z"))? };
        COMPILED.lock().expect("regex cache lock").insert(pattern.to_owned(), r.clone());
        Ok(r)
    }
    /// `Regex.matches(input)`: the entire input matches. Inputs that exceed the backtracking
    /// limit count as non-matching (Java would recurse/overflow instead).
    pub fn matches(&self, input: &str) -> bool {
        self.full.is_match(input).unwrap_or(false)
    }
    /// `Regex.containsMatchIn(input)`.
    pub fn contains_match_in(&self, input: &str) -> bool {
        self.find.is_match(input).unwrap_or(false)
    }
    /// `Regex.find(input)?.range` as byte offsets.
    pub fn find(&self, input: &str) -> Option<(usize, usize)> {
        self.find.find(input).ok().flatten().map(|m| (m.start(), m.end()))
    }
    /// The unanchored regex (for captures, `findAll`, `replace`).
    pub fn regex(&self) -> &fancy_regex::Regex {
        &self.find
    }
    pub fn as_str(&self) -> &str {
        self.find.as_str()
    }
}

/// `config(default) { it.toRegex() }`.
pub fn regex(meta: &RuleMeta, config: &Config, key: &str, default: &str) -> JavaRegex {
    let pattern = config.str_or(key, default);
    JavaRegex::new(&pattern).unwrap_or_else(|e| invalid_config(meta, key, format!("invalid regex {pattern:?}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_regex() {
        let r = JavaRegex::new("[a-z]+(?=X)").unwrap();
        assert!(r.contains_match_in("12abX"));
        assert!(!r.matches("abX"));
        assert!(JavaRegex::new("ab|c").unwrap().matches("c"));
    }
}
