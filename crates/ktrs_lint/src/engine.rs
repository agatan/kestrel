//! Runs configured rules over files (detekt `Analyzer` equivalent).

use std::path::Path;

use rayon::prelude::*;

use crate::config::Config;
use crate::glob::{Glob, GlobError};
use crate::line_index::LineIndex;
use crate::rule::{FileContext, Finding, KindIndex, Rule, RuleProvider};
use crate::suppress::Suppressions;

/// Per-rule wall time of the lint phase, summed over files and threads (`KTRS_LINT_PROFILE=1`).
pub mod profile {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    use rustc_hash::FxHashMap;

    static ENABLED: OnceLock<bool> = OnceLock::new();
    static TOTALS: Mutex<Option<FxHashMap<&'static str, (Duration, u64)>>> = Mutex::new(None);

    pub fn enabled() -> bool {
        *ENABLED.get_or_init(|| std::env::var_os("KTRS_LINT_PROFILE").is_some())
    }

    /// Times `f` under `key` when profiling is enabled.
    #[inline]
    pub fn time<T>(key: &'static str, f: impl FnOnce() -> T) -> T {
        if !enabled() {
            return f();
        }
        let t = Instant::now();
        let r = f();
        add(key, t.elapsed());
        r
    }

    pub fn add(key: &'static str, d: Duration) {
        let mut totals = TOTALS.lock().expect("lint profile lock");
        let e = totals.get_or_insert_with(FxHashMap::default).entry(key).or_default();
        e.0 += d;
        e.1 += 1;
    }

    /// The `rows` largest entries, one per line.
    pub fn report(rows: usize) -> String {
        let totals = TOTALS.lock().expect("lint profile lock");
        let mut v: Vec<_> = totals.iter().flatten().map(|(k, v)| (*k, *v)).collect();
        v.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
        let sum: Duration = v.iter().map(|e| e.1 .0).sum();
        let mut out = format!("lint profile: {sum:?} summed over threads\n");
        for (k, (d, n)) in v.into_iter().take(rows) {
            out.push_str(&format!("{:>10.1} ms {:>5.1}% {n:>8} {k}\n", d.as_secs_f64() * 1e3, d.as_secs_f64() * 100.0 / sum.as_secs_f64()));
        }
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

impl Severity {
    fn parse(s: &str) -> Severity {
        match s.to_ascii_lowercase().as_str() {
            "warning" => Severity::Warning,
            "info" => Severity::Info,
            _ => Severity::Error,
        }
    }
}

/// A reported issue with resolved location.
#[derive(Clone, Debug)]
pub struct Issue {
    pub finding: Finding,
    pub path: String,
    pub line: u32,
    pub column: u32,
    pub end_line: u32,
    pub end_column: u32,
    pub severity: Severity,
    /// Suppressed with reason "Auto correct" (excluded from build failure).
    pub auto_corrected: bool,
    /// detekt's `Entity.signature` of the finding's element (baseline ids).
    pub signature: String,
}

impl Issue {
    /// detekt's `Issue.baselineId`: `<rule>:<file name>:<signature>`.
    pub fn baseline_id(&self) -> String {
        let file_name = std::path::Path::new(&self.path).file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
        format!("{}:{}:{}", self.finding.rule, file_name, self.signature)
    }
}

/// `FileContext::file_serial` of the next linted file.
static NEXT_FILE_SERIAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct PathFilter {
    includes: Vec<Glob>,
    excludes: Vec<Glob>,
}

/// The distinct path filters of an engine's rules (most rules of a rule set share the same
/// `includes`/`excludes`): each is matched once per file.
#[derive(Default)]
struct PathFilters {
    filters: Vec<PathFilter>,
    by_patterns: rustc_hash::FxHashMap<(Vec<String>, Vec<String>), usize>,
}

impl PathFilters {
    /// The filter of a rule or rule set configuration (`None`: no `includes`/`excludes`).
    fn from_config(&mut self, c: &Config) -> Result<Option<usize>, GlobError> {
        let inc = c.str_list_or("includes", &[]);
        let exc = c.str_list_or("excludes", &[]);
        if inc.is_empty() && exc.is_empty() {
            return Ok(None);
        }
        if let Some(i) = self.by_patterns.get(&(inc.clone(), exc.clone())) {
            return Ok(Some(*i));
        }
        let filter = PathFilter {
            includes: inc.iter().map(|g| Glob::new(g)).collect::<Result<_, _>>()?,
            excludes: exc.iter().map(|g| Glob::new(g)).collect::<Result<_, _>>()?,
        };
        self.filters.push(filter);
        self.by_patterns.insert((inc, exc), self.filters.len() - 1);
        Ok(Some(self.filters.len() - 1))
    }
}

impl PathFilter {
    fn is_ignored(&self, rel: &str) -> bool {
        let included = self.includes.is_empty() || self.includes.iter().any(|g| g.matches(rel));
        let excluded = self.excludes.iter().any(|g| g.matches(rel));
        !(included && !excluded)
    }
}

struct ConfiguredRule {
    rule: std::sync::Arc<dyn Rule>,
    /// Indices into the engine's [`PathFilters`].
    filter: Option<usize>,
    set_filter: Option<usize>,
    severity: Severity,
    aliases: Vec<String>,
    /// detekt `Rule.autoCorrect`: rule `autoCorrect` (default false) and not disabled by the
    /// rule set.
    autocorrect: bool,
    /// detekt's `AnnotationSuppressor`: `ignoreAnnotated` of the rule (annotation names or
    /// fully qualified name globs); findings under code annotated with one are dropped.
    ignore_annotated: Vec<crate::rules::detekt::common::JavaRegex>,
    /// detekt's `FunctionSuppressor`: `ignoreFunction` of the rule; findings under the
    /// definition of a matching function are dropped.
    ignore_function: Vec<crate::rules::detekt::typed_util::FunctionMatcher>,
}

/// detekt's rule activation and settings (`RuleDescriptor.getRules`); `defaults` is the rule's own
/// configuration below the detekt config (custom rules).
fn configure(
    meta: &crate::rule::RuleMeta,
    config: &Config,
    defaults: Option<&Config>,
    filters: &mut PathFilters,
    create: impl FnOnce(&Config) -> std::sync::Arc<dyn Rule>,
) -> Result<Option<ConfiguredRule>, GlobError> {
    let set_cfg = config.sub(meta.rule_set);
    if !set_cfg.bool_or("active", true) {
        return Ok(None);
    }
    let mut cfg = set_cfg.sub(meta.id);
    if let Some(d) = defaults {
        cfg = cfg.with_fallback(d);
    }
    if !cfg.bool_or("active", meta.active_by_default) {
        return Ok(None);
    }
    Ok(Some(ConfiguredRule {
        rule: create(&cfg),
        filter: filters.from_config(&cfg)?,
        set_filter: filters.from_config(&set_cfg)?,
        // detekt `computeSeverity`: rule, then rule set, then error.
        severity: Severity::parse(&cfg.str_or("severity", &set_cfg.str_or("severity", "error"))),
        aliases: cfg.str_list_or("aliases", &[]),
        autocorrect: cfg.bool_or("autoCorrect", false) && set_cfg.bool_or("autoCorrect", true),
        ignore_annotated: cfg.str_list_or("ignoreAnnotated", &[]).iter().map(|g| crate::rules::detekt::style::util_part1::fully_qualified_name_glob_to_regex(meta, "ignoreAnnotated", g)).collect(),
        ignore_function: cfg
            .str_list_or("ignoreFunction", &[])
            .iter()
            .map(|g| {
                crate::rules::detekt::typed_util::FunctionMatcher::from_signature(g)
                    .unwrap_or_else(|| crate::rules::detekt::common::invalid_config(meta, "ignoreFunction", format!("malformed function signature {g:?}")))
            })
            .collect(),
    }))
}

pub struct Engine {
    rules: Vec<ConfiguredRule>,
    filters: PathFilters,
    /// detekt `--analysis-mode full`: rules requiring types are instantiated.
    type_resolution: bool,
    base_path: String,
    pub autocorrect: bool,
}

impl Engine {
    /// Instantiate all active rules of `providers` according to `config` (detekt semantics:
    /// a rule runs if its rule set is active and the rule's `active` is true).
    ///
    /// Rules with `requires_types` are not run (detekt's `--analysis-mode light`, used by the plain
    /// `detekt` Gradle task); see [`Engine::with_type_resolution`].
    pub fn new(providers: &[RuleProvider], config: &Config, base_path: &Path) -> Result<Engine, GlobError> {
        Engine::build(providers, config, base_path, false)
    }

    /// Like [`Engine::new`] in detekt's `--analysis-mode full` (Gradle tasks with a classpath, e.g.
    /// `detektMain`): rules with `requires_types` run too. Files are then linted with
    /// [`Engine::lint_with_semantic`].
    pub fn with_type_resolution(providers: &[RuleProvider], config: &Config, base_path: &Path) -> Result<Engine, GlobError> {
        Engine::build(providers, config, base_path, true)
    }

    fn build(providers: &[RuleProvider], config: &Config, base_path: &Path, type_resolution: bool) -> Result<Engine, GlobError> {
        let mut rules = Vec::new();
        let mut filters = PathFilters::default();
        for p in providers {
            // `RuleDescriptor.getRules`: `active && executable`.
            if p.meta.requires_types && !type_resolution {
                continue;
            }
            if let Some(r) = configure(&p.meta, config, None, &mut filters, |cfg| std::sync::Arc::from((p.create)(&p.meta, cfg)))? {
                rules.push(r);
            }
        }
        Ok(Engine { rules, filters, type_resolution, base_path: base_path.to_string_lossy().into_owned(), autocorrect: false })
    }

    /// Adds rules defined at runtime (`ktrs-rules.yml`), configured like built-in rules: the
    /// detekt config entry under the rule's rule set overrides the rule's own `defaults`.
    pub fn add_custom_rules(&mut self, custom: &[crate::custom::CustomRule], config: &Config) -> Result<(), GlobError> {
        for c in custom {
            if c.meta.requires_types && !self.type_resolution {
                continue;
            }
            if let Some(r) = configure(&c.meta, config, Some(&c.defaults), &mut self.filters, |cfg| (c.create)(cfg))? {
                self.rules.push(r);
            }
        }
        Ok(())
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// Number of active rules that need type resolution.
    pub fn type_aware_rule_count(&self) -> usize {
        self.rules.iter().filter(|r| r.rule.meta().requires_types).count()
    }

    pub fn type_resolution(&self) -> bool {
        self.type_resolution
    }

    fn relative(&self, path: &str) -> String {
        let rel = path.strip_prefix(&self.base_path).map(|r| r.trim_start_matches('/')).unwrap_or(path);
        format!("./{rel}")
    }

    /// Lint one parsed file without semantic model (rules requiring types are skipped).
    pub fn lint(&self, path: &str, tree: &ktrs_syntax::SyntaxTree) -> Vec<Issue> {
        self.lint_with_semantic(path, tree, None)
    }

    /// Lint one parsed file with its semantic model (`tree` must be the tree the model was built
    /// on). Without a model, rules requiring types are skipped for this file.
    pub fn lint_with_semantic(&self, path: &str, tree: &ktrs_syntax::SyntaxTree, semantic: Option<&dyn ktrs_semantic::SemanticBackend>) -> Vec<Issue> {
        let rel = self.relative(path);
        let (lines, kinds, suppressions) = profile::time("<engine: file indexes>", || {
            let lines = LineIndex::new(tree.text());
            let kinds = KindIndex::build(tree);
            let suppressions = Suppressions::build(tree, &kinds);
            (lines, kinds, suppressions)
        });
        let mut ctx = FileContext {
            path,
            rel_path: &rel,
            tree,
            lines: &lines,
            kind_index: &kinds,
            findings: Vec::new(),
            current: None,
            autocorrect: self.autocorrect,
            semantic,
            file_serial: NEXT_FILE_SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        };
        let ignored: Vec<bool> = self.filters.filters.iter().map(|f| f.is_ignored(&rel)).collect();
        let mut issues = Vec::new();
        for r in &self.rules {
            if r.set_filter.is_some_and(|f| ignored[f]) || r.filter.is_some_and(|f| ignored[f]) {
                continue;
            }
            let meta = r.rule.meta();
            if meta.requires_types && semantic.is_none() {
                continue;
            }
            if suppressions.is_suppressed(tree, ktrs_syntax::NodeId::ROOT, meta.id, meta.rule_set, &r.aliases) {
                continue;
            }
            ctx.current = Some(meta);
            // `--auto-correct` off wraps the config in detekt's DisabledAutoCorrectConfig.
            ctx.autocorrect = self.autocorrect && r.autocorrect;
            profile::time(meta.id, || r.rule.check(&mut ctx));
            let sem = ctx.semantic();
            // Built on the first finding of a rule with `ignoreAnnotated` (it reads the imports).
            let mut excluder: Option<crate::rules::detekt::typed_util::AnnotationExcluder<'_>> = None;
            for f in ctx.findings.drain(..) {
                if suppressions.is_suppressed(tree, f.element, meta.id, meta.rule_set, &r.aliases) {
                    continue;
                }
                // detekt `buildSuppressors`: the finding's element or an element around it is
                // annotated with an `ignoreAnnotated` annotation, or lies in the definition of an
                // `ignoreFunction` function.
                if !r.ignore_annotated.is_empty() {
                    let excluder = excluder.get_or_insert_with(|| {
                        crate::rules::detekt::typed_util::AnnotationExcluder::with_matcher(tree, |name: &str| r.ignore_annotated.iter().any(|x| x.matches(name)))
                    });
                    if std::iter::once(f.element).chain(tree.ancestors(f.element)).any(|n| excluder.should_exclude(tree, sem, n)) {
                        continue;
                    }
                }
                if !r.ignore_function.is_empty()
                    && std::iter::once(f.element)
                        .chain(tree.ancestors(f.element))
                        .any(|n| tree.kind(n) == ktrs_syntax::kind::SyntaxKind::FUN && r.ignore_function.iter().any(|m| m.matches_declaration(tree, sem, n)))
                {
                    continue;
                }
                let (line, column) = lines.line_col(tree.text(), f.start);
                let (end_line, end_column) = lines.line_col(tree.text(), f.end);
                // KtlintRule.emitFinding: correctable findings of an autocorrecting rule carry the
                // suppress reason "Auto correct" and do not fail the build.
                let auto_corrected = f.correctable && ctx.autocorrect;
                let file_name = std::path::Path::new(path).file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                let signature = crate::signature::full_signature(tree, f.element, &file_name);
                issues.push(Issue { finding: f, path: path.to_owned(), line, column, end_line, end_column, severity: r.severity, auto_corrected, signature });
            }
        }
        issues
    }

    /// Parse and lint many files in parallel. Results are sorted by (path, offset, rule).
    pub fn lint_files(&self, files: &[(String, String)]) -> Vec<Issue> {
        let mut issues: Vec<Issue> = files
            .par_iter()
            .flat_map_iter(|(path, text)| {
                let text = normalize_line_separators(text);
                let tree = if path.ends_with(".kts") { ktrs_syntax::parse_script(&text) } else { ktrs_syntax::parse_file(&text) };
                let issues = self.lint(path, &tree);
                ktrs_syntax::recycle(tree);
                issues
            })
            .collect();
        issues.sort_by(|a, b| (&a.path, a.finding.start, a.finding.rule).cmp(&(&b.path, b.finding.start, b.finding.rule)));
        issues
    }
}

/// detekt analyzes the PSI text of a file, which IntelliJ loads with line separators converted to
/// `\n` (`KtFileModifier` converts back with the detected separator when writing fixes). Rules
/// therefore never see `\r\n`/`\r`; positions are those of the normalized text, which has the
/// same lines and columns.
pub fn normalize_line_separators(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('\r') {
        return std::borrow::Cow::Borrowed(text);
    }
    std::borrow::Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
}

#[cfg(test)]
mod line_separator_tests {
    use super::*;

    #[test]
    fn crlf_is_normalized_before_linting() {
        let config = Config::from_yaml_str("ktlint:\n  EnumWrapping:\n    active: true\n").unwrap();
        let providers: Vec<_> = crate::rules::all().into_iter().filter(|p| p.meta.id == "EnumWrapping").collect();
        let engine = Engine::new(&providers, &config, Path::new("")).unwrap();
        let code = "enum class E(val v: Int) {\r\n    A(1),\r\n    B(2),\r\n    ;\r\n\r\n    companion object\r\n}\r\n";
        assert!(engine.lint_files(&[("E.kt".to_owned(), code.to_owned())]).is_empty());
    }
}

/// detekt's rule-level suppressors (`dev.detekt.core.suppressors`): self-written cases.
#[cfg(test)]
mod suppressor_tests {
    use super::*;

    /// Lines of the findings of `rule` (in `rule_set`) with `settings` as the rule's config.
    fn lines(rule_set: &str, rule: &str, settings: &str, code: &str) -> Vec<u32> {
        let config = Config::from_yaml_str(&format!("{rule_set}:\n  {rule}:\n    active: true\n    {settings}\n")).unwrap();
        let providers: Vec<_> = crate::rules::all().into_iter().filter(|p| p.meta.id == rule).collect();
        assert_eq!(providers.len(), 1, "rule {rule}");
        let engine = Engine::new(&providers, &config, Path::new("")).unwrap();
        engine.lint_files(&[("S.kt".to_owned(), code.to_owned())]).iter().map(|i| i.line).collect()
    }

    const SPEC: &str = "package sample\n\nimport org.junit.jupiter.api.Nested\nimport org.junit.jupiter.api.Test\n\nclass Spec {\n    @Test\n    fun `should match`() {}\n\n    fun `not a test`() {}\n\n    @Nested\n    inner class `when nested` {\n        @Test\n        fun `also a test`() {}\n    }\n\n    inner class `not nested`\n}\n";

    #[test]
    fn ignore_annotated_by_simple_name() {
        assert_eq!(lines("naming", "FunctionNaming", "ignoreAnnotated: []", SPEC), [8, 10, 15]);
        assert_eq!(lines("naming", "FunctionNaming", "ignoreAnnotated: ['Test']", SPEC), [10]);
    }

    #[test]
    fn ignore_annotated_by_fully_qualified_name_uses_the_imports() {
        // Top-level classes: ClassNaming does not visit classes inside classes.
        let spec = "package sample\n\nimport org.junit.jupiter.api.Nested\n\n@Nested\nclass `when nested`\n\nclass `not nested`\n";
        assert_eq!(lines("naming", "ClassNaming", "ignoreAnnotated: []", spec), [6, 8]);
        assert_eq!(lines("naming", "ClassNaming", "ignoreAnnotated: ['org.junit.jupiter.api.Nested']", spec), [8]);
        assert_eq!(lines("naming", "ClassNaming", "ignoreAnnotated: ['org.junit.jupiter.api.*']", spec), [8]);
        // Another annotation of the same simple name is not excluded.
        assert_eq!(lines("naming", "ClassNaming", "ignoreAnnotated: ['org.example.Nested']", spec), [6, 8]);
    }

    #[test]
    fn ignore_annotated_covers_everything_under_the_annotated_element() {
        // The function in the `@Nested` class is under an annotated class.
        assert_eq!(lines("naming", "FunctionNaming", "ignoreAnnotated: ['Nested']", SPEC), [8, 10]);
        let code = "annotation class Preview\n\n@Preview\nfun a() {\n    println(42)\n}\n\nfun b() {\n    println(43)\n}\n";
        assert_eq!(lines("style", "MagicNumber", "ignoreAnnotated: ['Preview']", &format!("package sample\n\n{code}")), [11]);
        // Without types detekt guesses the annotation's name from the imports and the package
        // (`FullQualifiedNameGuesser`): in a file with neither, nothing is guessed.
        assert_eq!(lines("style", "MagicNumber", "ignoreAnnotated: ['Preview']", code), [5, 9]);
    }

    #[test]
    fn ignore_function_by_name_or_fully_qualified_name() {
        let code = "package sample\n\nfun a() {\n    println(42)\n}\n\nclass C {\n    fun b() {\n        println(43)\n    }\n}\n";
        assert_eq!(lines("style", "MagicNumber", "ignoreFunction: []", code), [4, 9]);
        assert_eq!(lines("style", "MagicNumber", "ignoreFunction: ['a']", code), [9]);
        assert_eq!(lines("style", "MagicNumber", "ignoreFunction: ['sample.a', 'sample.C.b']", code), Vec::<u32>::new());
        assert_eq!(lines("style", "MagicNumber", "ignoreFunction: ['other.a']", code), [4, 9]);
        // A signature with parameters only matches under full analysis.
        assert_eq!(lines("style", "MagicNumber", "ignoreFunction: ['a()']", code), [4, 9]);
    }
}

/// Apply autocorrect edits of one file's issues to its (LF-normalized) text. Edits are applied
/// in offset order; an edit overlapping an already applied one is skipped, like a second
/// autocorrect pass would re-evaluate it. Returns `None` if nothing changes.
pub fn apply_edits(normalized_text: &str, issues: &[&Issue]) -> Option<String> {
    let mut edits: Vec<&crate::rule::Edit> = issues.iter().flat_map(|i| i.finding.edits.iter()).collect();
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|e| (e.start, e.end));
    let mut out = String::with_capacity(normalized_text.len());
    let mut pos = 0u32;
    for e in edits {
        if e.start < pos {
            continue;
        }
        out.push_str(&normalized_text[pos as usize..e.start as usize]);
        out.push_str(&e.replacement);
        pos = e.end;
    }
    out.push_str(&normalized_text[pos as usize..]);
    (out != normalized_text).then_some(out)
}

/// Restore the original line separator (detekt writes corrected files with the separator
/// the file was read with).
pub fn restore_line_separators(original: &str, normalized: String) -> String {
    if original.contains("\r\n") {
        normalized.replace('\n', "\r\n")
    } else {
        normalized
    }
}
