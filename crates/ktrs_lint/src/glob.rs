//! Java NIO glob patterns (`FileSystem.getPathMatcher("glob:...")`), as used by detekt's
//! `includes`/`excludes`. Port of the semantics of `sun.nio.fs.Globs.toRegexPattern`
//! (Unix flavour): `*` stays within a path segment, `**` crosses segments, `?` matches one
//! non-separator char, `{a,b}` alternation (not nested), `[...]` classes.

use regex::Regex;

#[derive(Debug, Clone)]
pub struct Glob {
    regex: Regex,
}

#[derive(Debug)]
pub struct GlobError(pub String);

impl std::fmt::Display for GlobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid glob: {}", self.0)
    }
}
impl std::error::Error for GlobError {}

const REGEX_META: &str = ".^$+{[]|()";
const GLOB_META: &str = "\\*?[{";

impl Glob {
    /// Compiled once per pattern and process (every engine compiles the rules' `excludes`).
    pub fn new(pattern: &str) -> Result<Glob, GlobError> {
        static COMPILED: std::sync::LazyLock<std::sync::Mutex<rustc_hash::FxHashMap<String, Glob>>> = std::sync::LazyLock::new(Default::default);
        if let Some(g) = COMPILED.lock().expect("glob cache lock").get(pattern) {
            return Ok(g.clone());
        }
        let g = Glob::compile(pattern)?;
        COMPILED.lock().expect("glob cache lock").insert(pattern.to_owned(), g.clone());
        Ok(g)
    }

    fn compile(pattern: &str) -> Result<Glob, GlobError> {
        let pattern = pattern.strip_prefix("glob:").unwrap_or(pattern);
        if pattern.starts_with("regex:") {
            return Err(GlobError(format!("{pattern}: only glob patterns are supported")));
        }
        let re = to_regex(pattern)?;
        let regex = Regex::new(&re).map_err(|e| GlobError(format!("{pattern}: {e}")))?;
        Ok(Glob { regex })
    }

    pub fn matches(&self, path: &str) -> bool {
        self.regex.is_match(path)
    }
}

fn to_regex(glob: &str) -> Result<String, GlobError> {
    let chars: Vec<char> = glob.chars().collect();
    let mut re = String::from("^");
    let mut in_group = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '\\' => {
                if i == chars.len() {
                    return Err(GlobError("no character to escape".into()));
                }
                let next = chars[i];
                if GLOB_META.contains(next) || REGEX_META.contains(next) {
                    re.push('\\');
                }
                re.push(next);
                i += 1;
            }
            '/' => re.push('/'),
            '[' => {
                re.push_str("[[^/]&&[");
                if i < chars.len() && chars[i] == '^' {
                    re.push_str("\\^");
                    i += 1;
                } else {
                    if i < chars.len() && chars[i] == '!' {
                        re.push('^');
                        i += 1;
                    }
                    if i < chars.len() && chars[i] == '-' {
                        re.push('-');
                        i += 1;
                    }
                }
                let mut has_range_start = false;
                let mut last = '\0';
                while i < chars.len() {
                    let c = chars[i];
                    i += 1;
                    if c == ']' {
                        break;
                    }
                    if c == '/' {
                        return Err(GlobError("explicit 'name separator' in class".into()));
                    }
                    if c == '\\' || c == '[' || (c == '&' && i < chars.len() && chars[i] == '&') {
                        re.push('\\');
                    }
                    re.push(c);
                    if c == '-' {
                        if !has_range_start {
                            return Err(GlobError("invalid range".into()));
                        }
                        if i >= chars.len() {
                            break;
                        }
                        let c2 = chars[i];
                        i += 1;
                        if c2 < last {
                            return Err(GlobError("invalid range".into()));
                        }
                        re.push(c2);
                        has_range_start = false;
                    } else {
                        has_range_start = true;
                        last = c;
                    }
                }
                re.push_str("]]");
            }
            '{' => {
                if in_group {
                    return Err(GlobError("cannot nest groups".into()));
                }
                re.push_str("(?:(?:");
                in_group = true;
            }
            '}' => {
                if in_group {
                    re.push_str("))");
                    in_group = false;
                } else {
                    re.push('}');
                }
            }
            ',' => {
                if in_group {
                    re.push_str(")|(?:");
                } else {
                    re.push(',');
                }
            }
            '*' => {
                if i < chars.len() && chars[i] == '*' {
                    re.push_str(".*");
                    i += 1;
                } else {
                    re.push_str("[^/]*");
                }
            }
            '?' => re.push_str("[^/]"),
            _ => {
                if REGEX_META.contains(c) {
                    re.push('\\');
                }
                re.push(c);
            }
        }
    }
    if in_group {
        return Err(GlobError("missing '}'".into()));
    }
    re.push('$');
    // Java's `[[^/]&&[...]]` intersection syntax maps to the regex crate's `[^/&&[...]]`.
    Ok(re.replace("[[^/]&&[", "[[^/]&&["))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detekt_style_patterns() {
        let g = Glob::new("**/test/**").unwrap();
        assert!(g.matches("./emr/src/test/kotlin/A.kt"));
        assert!(!g.matches("./emr/src/main/kotlin/A.kt"));
        let g = Glob::new("**/hrn/HRN.kt").unwrap();
        assert!(g.matches("./shared/src/main/kotlin/jp/hrn/HRN.kt"));
        let g = Glob::new("**/*.kts").unwrap();
        assert!(g.matches("./build.gradle.kts"));
        assert!(!g.matches("./a/b.kt"));
        let g = Glob::new("**/{test,androidTest}/**").unwrap();
        assert!(g.matches("./x/androidTest/y.kt"));
        let g = Glob::new("*.kt").unwrap();
        assert!(!g.matches("./a.kt"));
        let g = Glob::new("**/[ab]?.kt").unwrap();
        assert!(g.matches("./x/ac.kt"));
        assert!(!g.matches("./x/cc.kt"));
    }
}
