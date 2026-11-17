//! detekt-compatible configuration (`detekt.yml`).
//!
//! Semantics follow detekt's `YamlConfig` + `CompositeConfig`: with
//! `buildUponDefaultConfig`, lookups fall back from the user config to the default config.

use std::sync::Arc;

use yaml_rust2::{Yaml, YamlLoader};

#[derive(Debug)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ConfigError {}

/// A node of a shared YAML document: the value at `path` (mapping keys from the root).
/// Sub-configs share their documents instead of copying subtrees (an engine takes thousands
/// of sub-configs of the default config).
#[derive(Clone, Debug)]
struct Layer {
    doc: Arc<Yaml>,
    path: Arc<[Yaml]>,
}

impl Layer {
    fn node(&self) -> &Yaml {
        let mut node = &*self.doc;
        for key in self.path.iter() {
            node = match node {
                Yaml::Hash(h) => h.get(key).expect("a layer's path exists in its document"),
                _ => unreachable!("a layer's path goes through mappings"),
            };
        }
        node
    }
}

/// A (possibly layered) configuration node.
#[derive(Clone, Debug)]
pub struct Config {
    /// Layers from highest to lowest priority, all pointing at the same logical path.
    layers: Arc<[Layer]>,
    /// The config this one was obtained from with `sub` (detekt `Config.parent`).
    parent: Option<Arc<Config>>,
}

impl Config {
    pub fn empty() -> Config {
        Config { layers: Arc::from(vec![]), parent: None }
    }

    pub fn from_yaml_str(text: &str) -> Result<Config, ConfigError> {
        let docs = YamlLoader::load_from_str(text).map_err(|e| ConfigError(format!("invalid YAML: {e}")))?;
        let doc = docs.into_iter().next().unwrap_or(Yaml::Hash(Default::default()));
        match doc {
            Yaml::Hash(_) | Yaml::Null => Ok(Config { layers: Arc::from(vec![Layer { doc: Arc::new(doc), path: Arc::from(vec![]) }]), parent: None }),
            other => Err(ConfigError(format!("config root must be a mapping, got {other:?}"))),
        }
    }

    /// `CompositeConfig(lookFirst = self, lookSecond = fallback)`.
    pub fn with_fallback(&self, fallback: &Config) -> Config {
        let mut v: Vec<Layer> = self.layers.to_vec();
        v.extend(fallback.layers.iter().cloned());
        Config { layers: Arc::from(v), parent: None }
    }

    /// `subConfig(key)`.
    pub fn sub(&self, key: &str) -> Config {
        let key = Yaml::String(key.to_owned());
        let v: Vec<Layer> = self
            .layers
            .iter()
            .filter(|l| match l.node() {
                Yaml::Hash(h) => h.get(&key).is_some_and(|y| !matches!(y, Yaml::Null | Yaml::BadValue)),
                _ => false,
            })
            .map(|l| Layer { doc: l.doc.clone(), path: l.path.iter().chain([&key]).cloned().collect() })
            .collect();
        Config { layers: Arc::from(v), parent: Some(Arc::new(self.clone())) }
    }

    /// The config this one was obtained from (`Config.parent`), e.g. the rule set config of a
    /// rule config.
    pub fn parent(&self) -> Option<&Config> {
        self.parent.as_deref()
    }

    /// The config at the top of the [`Config::parent`] chain.
    pub fn root(&self) -> &Config {
        let mut c = self;
        while let Some(p) = c.parent() {
            c = p;
        }
        c
    }

    fn raw(&self, key: &str) -> Option<&Yaml> {
        let key = Yaml::String(key.to_owned());
        self.layers.iter().find_map(|l| match l.node() {
            Yaml::Hash(h) => h.get(&key).filter(|y| !matches!(y, Yaml::Null | Yaml::BadValue)),
            _ => None,
        })
    }

    pub fn has(&self, key: &str) -> bool {
        self.raw(key).is_some()
    }

    pub fn bool_or(&self, key: &str, default: bool) -> bool {
        match self.raw(key) {
            Some(Yaml::Boolean(b)) => *b,
            Some(Yaml::String(s)) => s.parse().unwrap_or(default),
            _ => default,
        }
    }

    pub fn int_or(&self, key: &str, default: i64) -> i64 {
        match self.raw(key) {
            Some(Yaml::Integer(i)) => *i,
            Some(Yaml::String(s)) => s.parse().unwrap_or(default),
            _ => default,
        }
    }

    pub fn str_or(&self, key: &str, default: &str) -> String {
        match self.raw(key) {
            Some(Yaml::String(s)) => s.clone(),
            Some(Yaml::Integer(i)) => i.to_string(),
            Some(Yaml::Boolean(b)) => b.to_string(),
            Some(Yaml::Real(r)) => r.clone(),
            _ => default.to_owned(),
        }
    }

    /// List of strings; detekt also accepts a comma separated string.
    pub fn str_list_or(&self, key: &str, default: &[&str]) -> Vec<String> {
        match self.raw(key) {
            Some(Yaml::Array(a)) => a
                .iter()
                .filter_map(|y| match y {
                    Yaml::String(s) => Some(s.clone()),
                    Yaml::Integer(i) => Some(i.to_string()),
                    _ => None,
                })
                .collect(),
            Some(Yaml::String(s)) => s.split(',').map(|x| x.trim().to_owned()).filter(|x| !x.is_empty()).collect(),
            _ => default.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    /// Raw YAML for structured values (e.g. `ForbiddenComment.comments` objects).
    pub fn yaml(&self, key: &str) -> Option<&Yaml> {
        self.raw(key)
    }

    /// Keys present in any layer (for config validation).
    pub fn keys(&self) -> Vec<String> {
        let mut v = Vec::new();
        for l in self.layers.iter() {
            if let Yaml::Hash(h) = l.node() {
                for k in h.keys() {
                    if let Yaml::String(s) = k {
                        if !v.contains(s) {
                            v.push(s.clone());
                        }
                    }
                }
            }
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layered_lookup() {
        let user = Config::from_yaml_str("style:\n  MagicNumber:\n    active: false\n    excludes: ['**/test/**']\n").unwrap();
        let default = Config::from_yaml_str("style:\n  active: true\n  MagicNumber:\n    active: true\n    ignoreNumbers: ['-1', '0']\n").unwrap();
        let c = user.with_fallback(&default);
        let mn = c.sub("style").sub("MagicNumber");
        assert!(!mn.bool_or("active", true));
        assert_eq!(mn.str_list_or("ignoreNumbers", &[]), vec!["-1", "0"]);
        assert_eq!(mn.str_list_or("excludes", &[]), vec!["**/test/**"]);
        assert!(c.sub("style").bool_or("active", false));
    }
}
