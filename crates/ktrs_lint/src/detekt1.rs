//! The detekt 1.x configuration dialect, run on the ported detekt 2.0 rules.
//!
//! Projects on detekt 1.23 (Gradle plugin `io.gitlab.arturbosch.detekt`) write their config
//! for detekt 1.x. Differences to 2.0 that change findings, all taken from the two default
//! configurations (`detekt1/default_config.yml` of v1.23.8 vs `default_config.yml` of
//! 2.0.0-alpha.6), the 2.0 migration guide and the rule sources of both versions:
//! - the default config and the default `active` of rules are 1.23.8's; the ktlint wrapper is
//!   the `formatting` rule set of the `detekt-formatting` plugin (2.0: `ktlint`), whose default
//!   config detekt 1.x appends to the core default when the plugin is on the plugin classpath
//!   (`DefaultConfigProvider.configInputStream`);
//! - renamed and split rules ([`RENAMED`]): ktrs runs the 2.0 port under the 1.x id and rule set,
//!   so findings, `@Suppress`, baselines and config lookups use the 1.x names;
//! - rules that exist only in 1.x are not run: [`unported_active_rules`] lists the active ones;
//! - threshold parameters ([`PARAMS`]): 1.x reports at `>= threshold`, 2.0 at `> allowed...`;
//! - default suppression aliases were in the 1.x rule classes (`defaultRuleIdAliases`), not in
//!   the config ([`CODE_DEFAULTS`]);
//! - the build fails when the weighted issue count exceeds `build.maxIssues` ([`FailurePolicy`]),
//!   not on severity `error`.
//!
//! Rule behaviour differences between the 1.23.8 rules and the ported 2.0 rules are emulated per
//! rule where 1.23.8 is deterministic about them: a rule asks [`emulates_1x`] on its config and
//! switches to the 1.23.8 behaviour (each such branch cites the 1.23.8 source). Findings that
//! detekt 1.23.8 misses or adds only because its embedded Kotlin 2.0.21 (K1) compiler cannot read
//! the classpath (Kotlin metadata newer than 2.1, i.e. libraries and the stdlib of Kotlin 2.2+
//! projects) are not emulated. The `formatting` rules follow ktlint 1.8 except where ktlint 0.50
//! (detekt-formatting 1.23.8) was found to differ (`SpacingAroundColon`, `SpacingAroundParens`).

use std::sync::LazyLock;

use yaml_rust2::yaml::Hash;
use yaml_rust2::{Yaml, YamlLoader};

use crate::config::Config;
use crate::default_config::{config_from_yaml, with_missing_providers};
use crate::engine::Issue;
use crate::rule::{RuleMeta, RuleProvider};

/// `default-detekt-config.yml` of detekt 1.23.8.
pub const DEFAULT_CONFIG_YAML: &str = include_str!("detekt1/default_config.yml");
/// `config/config.yml` of detekt-formatting 1.23.8.
pub const FORMATTING_CONFIG_YAML: &str = include_str!("detekt1/formatting_config.yml");

/// The ktlint wrapper's rule set id in 1.x.
pub const FORMATTING: &str = "formatting";

/// Top-level key of the effective config of a detekt 1.x task (in [`CODE_DEFAULTS`], below every
/// user config): rules read it with [`emulates_1x`].
pub const DETEKT1_MARKER: &str = "ktrs-detekt1";

/// Whether the rule configured by `rule_config` runs for a detekt 1.x task, so it reports what
/// the 1.23.8 rule reports where that differs from the 2.0 rule.
pub fn emulates_1x(rule_config: &Config) -> bool {
    rule_config.root().bool_or(DETEKT1_MARKER, false)
}

/// Whether a detekt version (`detekt-cli` on the task's detekt classpath) is a 1.x release.
pub fn is_detekt1(version: &str) -> bool {
    version.split('.').next() == Some("1")
}

/// 1.x rule id -> the 2.0 rules it became (same rule set), from the migration guide's "Rule
/// renames" and the rules of the two default configs that exist in only one of them. The
/// 1.23.8 `UnnecessaryAbstractClass` reports both "no concrete member" and "no abstract member",
/// which 2.0 split; `UnusedPrivateMember` reports only private functions in 1.23.
pub const RENAMED: &[(&str, &[&str])] = &[
    ("CommentOverPrivateFunction", &["DocumentationOverPrivateFunction"]),
    ("CommentOverPrivateProperty", &["DocumentationOverPrivateProperty"]),
    ("EmptyKtFile", &["EmptyKotlinFile"]),
    ("FunctionMaxLength", &["FunctionNameMaxLength"]),
    ("FunctionMinLength", &["FunctionNameMinLength"]),
    ("MayBeConst", &["MayBeConstant"]),
    ("RedundantVisibilityModifierRule", &["RedundantVisibilityModifier"]),
    ("SpacingBetweenPackageAndImports", &["SpacingAfterPackageAndImports"]),
    ("UnnecessaryAbstractClass", &["AbstractClassCanBeConcreteClass", "AbstractClassCanBeInterface"]),
    ("UntilInsteadOfRangeTo", &["RangeUntilInsteadOfRangeTo"]),
    ("UnusedImports", &["UnusedImport"]),
    ("UnusedPrivateMember", &["UnusedPrivateFunction"]),
];

/// 1.x rules without `@RequiresTypeResolution` whose 2.0 port needs types; under a 1.x config the
/// port emulates the untyped 1.23.8 rule ([`emulates_1x`]).
const UNTYPED: &[&str] = &["UnusedPrivateProperty"];

/// How a 1.x parameter value becomes the 2.0 one.
#[derive(Clone, Copy, Debug)]
enum Conv {
    /// 1.x reports at `value >= threshold`, 2.0 at `value > allowed`.
    MinusOne,
    /// Same comparison and value.
    Same,
    /// `excludeStringsWithLessThan5Characters` -> `allowedWithLengthLessThan`.
    LengthFiveIfTrue,
}

/// (rule, 1.x keys (the first one set wins), 2.0 key, conversion): the "Threshold-style configs"
/// of the migration guide, each comparison checked in the rule sources of 1.23.8 and
/// 2.0.0-alpha.6 (`NestedScopeFunctions` and `NamedArguments` compare with `>` in both).
const PARAMS: &[(&str, &[&str], &str, Conv)] = &[
    ("CognitiveComplexMethod", &["threshold"], "allowedComplexity", Conv::MinusOne),
    ("ComplexCondition", &["threshold"], "allowedConditions", Conv::MinusOne),
    ("ComplexInterface", &["threshold"], "allowedDefinitions", Conv::MinusOne),
    ("CouldBeSequence", &["threshold"], "allowedOperations", Conv::MinusOne),
    ("CyclomaticComplexMethod", &["threshold"], "allowedComplexity", Conv::MinusOne),
    ("LargeClass", &["threshold"], "allowedLines", Conv::MinusOne),
    ("LongMethod", &["threshold"], "allowedLines", Conv::MinusOne),
    // `functionThreshold`/`constructorThreshold` fall back to the deprecated `threshold`.
    ("LongParameterList", &["functionThreshold", "threshold"], "allowedFunctionParameters", Conv::MinusOne),
    ("LongParameterList", &["constructorThreshold", "threshold"], "allowedConstructorParameters", Conv::MinusOne),
    ("MethodOverloading", &["threshold"], "allowedOverloads", Conv::MinusOne),
    ("NamedArguments", &["threshold"], "allowedArguments", Conv::Same),
    ("NestedBlockDepth", &["threshold"], "allowedDepth", Conv::MinusOne),
    ("NestedScopeFunctions", &["threshold"], "allowedDepth", Conv::Same),
    ("StringLiteralDuplication", &["threshold"], "allowedDuplications", Conv::MinusOne),
    ("StringLiteralDuplication", &["excludeStringsWithLessThan5Characters"], "allowedWithLengthLessThan", Conv::LengthFiveIfTrue),
    ("TooManyFunctions", &["thresholdInFiles"], "allowedFunctionsPerFile", Conv::MinusOne),
    ("TooManyFunctions", &["thresholdInClasses"], "allowedFunctionsPerClass", Conv::MinusOne),
    ("TooManyFunctions", &["thresholdInInterfaces"], "allowedFunctionsPerInterface", Conv::MinusOne),
    ("TooManyFunctions", &["thresholdInObjects"], "allowedFunctionsPerObject", Conv::MinusOne),
    ("TooManyFunctions", &["thresholdInEnums"], "allowedFunctionsPerEnum", Conv::MinusOne),
];

/// List parameters renamed without a change of meaning (1.x key, 2.0 key).
const LIST_PARAMS: &[(&str, &str, &str)] = &[("ForbiddenImport", "imports", "forbiddenImports")];

/// Code defaults of the 1.23.8 rules that are not in its default config: `defaultRuleIdAliases`
/// of the rule classes, and options 2.0 added whose 2.0 default differs from 1.x's behaviour
/// (`CastNullableToNonNullableType` of 1.23 considers platform types nullable).
const CODE_DEFAULTS: &str = "\
ktrs-detekt1: true
potential-bugs:
  CastNullableToNonNullableType:
    ignorePlatformTypes: false
  Deprecation:
    aliases: ['DEPRECATION']
  DoubleMutabilityForCollection:
    aliases: ['DoubleMutability']
  UnsafeCast:
    aliases: ['UNCHECKED_CAST']
complexity:
  CyclomaticComplexMethod:
    aliases: ['ComplexMethod']
coroutines:
  SuspendFunWithCoroutineScopeReceiver:
    aliases: ['SuspendFunctionOnCoroutineScope']
naming:
  ClassNaming:
    aliases: ['ClassName']
  FunctionMaxLength:
    aliases: ['FunctionMaxNameLength']
  FunctionMinLength:
    aliases: ['FunctionMinNameLength']
  FunctionNaming:
    aliases: ['FunctionName']
  InvalidPackageDeclaration:
    aliases: ['PackageDirectoryMismatch']
  PackageNaming:
    aliases: ['PackageName', 'PackageDirectoryMismatch']
style:
  MayBeConst:
    aliases: ['MayBeConstant']
  RedundantVisibilityModifierRule:
    aliases: ['RedundantVisibilityModifier']
  UnusedParameter:
    aliases: ['UNUSED_VARIABLE', 'UNUSED_PARAMETER', 'unused', 'UnusedPrivateMember']
  UnusedPrivateClass:
    aliases: ['unused']
  UnusedPrivateMember:
    aliases: ['UNUSED_VARIABLE', 'UNUSED_PARAMETER', 'unused']
  UnusedPrivateProperty:
    aliases: ['UNUSED_VARIABLE', 'UNUSED_PARAMETER', 'unused', 'UnusedPrivateMember']
  VarCouldBeVal:
    aliases: ['CanBeVal']
formatting:
  MaximumLineLength:
    aliases: ['MaxLineLength']
";

/// A rule of the 1.23.8 default configs.
struct Rule1 {
    rule_set: &'static str,
    id: &'static str,
    active: bool,
}

/// The rules of the 1.23.8 core and formatting default configs, in document order.
static RULES: LazyLock<(Vec<Rule1>, Vec<Rule1>)> = LazyLock::new(|| (rules_of(DEFAULT_CONFIG_YAML), rules_of(FORMATTING_CONFIG_YAML)));

fn rules_of(yaml: &str) -> Vec<Rule1> {
    let docs = YamlLoader::load_from_str(yaml).expect("embedded detekt 1.x default config is valid YAML");
    let Some(Yaml::Hash(root)) = docs.into_iter().next() else { panic!("embedded detekt 1.x default config is a mapping") };
    let mut out = Vec::new();
    for (set, rules) in root {
        let (Yaml::String(set), Yaml::Hash(rules)) = (set, rules) else { continue };
        // Rule sets and other sections share the top level; rules are the capitalized keys.
        let set: &'static str = Box::leak(set.into_boxed_str());
        for (id, rule) in rules {
            let (Yaml::String(id), Yaml::Hash(rule)) = (id, rule) else { continue };
            if !id.starts_with(|c: char| c.is_ascii_uppercase()) {
                continue;
            }
            let active = matches!(rule.get(&Yaml::String("active".to_owned())), Some(Yaml::Boolean(true)));
            out.push(Rule1 { rule_set: set, id: Box::leak(id.into_boxed_str()), active });
        }
    }
    out
}

static CORE_DEFAULT: LazyLock<Config> = LazyLock::new(|| {
    let core = Config::from_yaml_str(DEFAULT_CONFIG_YAML).expect("embedded detekt1/default_config.yml is valid YAML");
    core.with_fallback(&code_defaults())
});
static FORMATTING_DEFAULT: LazyLock<Config> = LazyLock::new(|| {
    let core = Config::from_yaml_str(DEFAULT_CONFIG_YAML).expect("embedded detekt1/default_config.yml is valid YAML");
    let formatting = Config::from_yaml_str(FORMATTING_CONFIG_YAML).expect("embedded detekt1/formatting_config.yml is valid YAML");
    core.with_fallback(&formatting).with_fallback(&code_defaults())
});

fn code_defaults() -> Config {
    Config::from_yaml_str(CODE_DEFAULTS).expect("CODE_DEFAULTS is valid YAML")
}

/// The 2.0 rule set of a 1.x rule set.
fn rule_set_2(set: &str) -> &str {
    if set == FORMATTING {
        crate::rules::ktlint::common::RULE_SET
    } else {
        set
    }
}

/// The rules ktrs runs for a detekt 1.x task, and the 1.x rules it cannot run.
pub struct Detekt1Rules {
    /// The ported 2.0 rules under their 1.x ids, rule sets and default activation.
    pub providers: Vec<RuleProvider>,
    /// `rule_set:Rule` of the 1.23.8 rules without a ported equivalent.
    pub unported: Vec<(&'static str, &'static str)>,
}

/// The detekt 1.23.8 rules (core, and `formatting` when detekt-formatting is a plugin of the
/// task) mapped to `ported` (the 2.0 rule providers).
pub fn rules(ported: &[RuleProvider], formatting: bool) -> Detekt1Rules {
    let (core, fmt) = &*RULES;
    let mut providers = Vec::new();
    let mut unported = Vec::new();
    for r in core.iter().chain(if formatting { fmt.iter() } else { [].iter() }) {
        let targets: &[&str] = RENAMED.iter().find(|(id, _)| *id == r.id).map(|(_, t)| *t).unwrap_or(std::slice::from_ref(&r.id));
        let set2 = rule_set_2(r.rule_set);
        let mut found = false;
        for t in targets {
            for p in ported.iter().filter(|p| p.meta.rule_set == set2 && p.meta.id == *t) {
                found = true;
                let requires_types = p.meta.requires_types && !UNTYPED.contains(&r.id);
                providers.push(RuleProvider { meta: RuleMeta { id: r.id, rule_set: r.rule_set, active_by_default: r.active, requires_types, ..p.meta.clone() }, create: p.create });
            }
        }
        if !found {
            unported.push((r.rule_set, r.id));
        }
    }
    Detekt1Rules { providers, unported }
}

/// detekt 1.x's default configuration (with the formatting plugin's when `formatting`).
pub fn detekt1_default_config(formatting: bool) -> &'static Config {
    if formatting {
        &FORMATTING_DEFAULT
    } else {
        &CORE_DEFAULT
    }
}

/// Effective configuration of a detekt 1.x task, like
/// [`crate::default_config::effective_config`] with 1.23.8's defaults, plus the parameters
/// of the 2.0 rules translated from the 1.x ones. `providers` are those of [`rules`] (plus
/// custom rule sets).
pub fn effective_config(user: Option<Config>, build_upon_default_config: bool, providers: &[RuleProvider], formatting: bool) -> Config {
    let base = detekt1_default_config(formatting);
    let config = match user {
        None => with_missing_providers(base, providers),
        Some(u) if build_upon_default_config => u.with_fallback(&with_missing_providers(base, providers)),
        // Without `buildUponDefaultConfig` only the rules the user activates run; the rule
        // classes' own defaults (aliases) still apply.
        Some(u) => u.with_fallback(&crate::default_config::active_layer(providers.iter(), |_| false)).with_fallback(&code_defaults()),
    };
    translated_params(&config, providers).with_fallback(&config)
}

/// A layer with the 2.0 parameter names of the 1.x parameters set in `config`.
fn translated_params(config: &Config, providers: &[RuleProvider]) -> Config {
    let mut root = Hash::new();
    let mut put = |set: &str, rule: Option<&str>, key: &str, value: Yaml| {
        let set = root.entry(Yaml::String(set.to_owned())).or_insert_with(|| Yaml::Hash(Hash::new()));
        let Yaml::Hash(set) = set else { unreachable!("rule set entries are mappings") };
        let target = match rule {
            Some(rule) => {
                let r = set.entry(Yaml::String(rule.to_owned())).or_insert_with(|| Yaml::Hash(Hash::new()));
                let Yaml::Hash(r) = r else { unreachable!("rule entries are mappings") };
                r
            }
            None => set,
        };
        target.insert(Yaml::String(key.to_owned()), value);
    };
    let mut seen = rustc_hash::FxHashSet::default();
    for p in providers {
        if !seen.insert((p.meta.rule_set, p.meta.id)) {
            continue;
        }
        let rc = config.sub(p.meta.rule_set).sub(p.meta.id);
        for (rule, keys, key2, conv) in PARAMS {
            if *rule != p.meta.id || rc.has(key2) {
                continue;
            }
            let Some(key) = keys.iter().find(|k| rc.has(k)) else { continue };
            let value = match conv {
                Conv::MinusOne => Yaml::Integer(rc.int_or(key, 0) - 1),
                Conv::Same => Yaml::Integer(rc.int_or(key, 0)),
                Conv::LengthFiveIfTrue => Yaml::Integer(if rc.bool_or(key, true) { 5 } else { 0 }),
            };
            put(p.meta.rule_set, Some(p.meta.id), key2, value);
        }
        for (rule, key, key2) in LIST_PARAMS {
            if *rule == p.meta.id && !rc.has(key2) {
                if let Some(v) = rc.yaml(key) {
                    put(p.meta.rule_set, Some(p.meta.id), key2, v.clone());
                }
            }
        }
    }
    // detekt-formatting 1.x: `android: true` selects the `android_studio` code style
    // (`FormattingRule.computeEditorConfigProperties`), otherwise `intellij_idea`.
    let fmt = config.sub(FORMATTING);
    if !fmt.has("code_style") {
        put(FORMATTING, None, "code_style", Yaml::String(if fmt.bool_or("android", false) { "android_studio" } else { "intellij_idea" }.to_owned()));
    }
    config_from_yaml(&Yaml::Hash(root))
}

/// The 1.x rules of `unported` that are active under `config`, as `rule_set:Rule`.
pub fn unported_active_rules(config: &Config, unported: &[(&'static str, &'static str)]) -> Vec<String> {
    unported
        .iter()
        .filter(|(set, id)| {
            let s = config.sub(set);
            s.bool_or("active", true) && s.sub(id).bool_or("active", false)
        })
        .map(|(set, id)| format!("{set}:{id}"))
        .collect()
}

/// detekt 1.x's build failure (`MaxIssueCheck`, `getOrComputeWeightedAmountOfIssues`): the sum
/// of the issues' weights (`build.weights.<rule>`, else `build.weights.<rule set>`, else 1;
/// auto-corrected issues only count unless `build.excludeCorrectable`) exceeds `build.maxIssues`
/// (unset or 0: no issue allowed, negative: any number).
#[derive(Clone, Debug)]
pub struct FailurePolicy {
    max_issues: Option<u64>,
    exclude_correctable: bool,
    weights: Config,
}

impl FailurePolicy {
    pub fn of(config: &Config) -> FailurePolicy {
        let build = config.sub("build");
        let max = build.int_or("maxIssues", 0);
        FailurePolicy { max_issues: (max >= 0).then_some(max as u64), exclude_correctable: build.bool_or("excludeCorrectable", false), weights: build.sub("weights") }
    }

    pub fn weighted_count<'a>(&self, issues: impl IntoIterator<Item = &'a Issue>) -> u64 {
        issues
            .into_iter()
            .filter(|i| !(self.exclude_correctable && i.auto_corrected))
            .map(|i| self.weights.int_or(i.finding.rule, self.weights.int_or(i.finding.rule_set, 1)).max(0) as u64)
            .sum()
    }

    pub fn fails(&self, weighted_count: u64) -> bool {
        self.max_issues.is_some_and(|max| weighted_count > max)
    }
}

/// The untyped findings of a detekt 1.x task with `user` config (`build_upon`:
/// `buildUponDefaultConfig`, `formatting`: detekt-formatting on the plugin classpath) on `code`
/// (as `A.kt`), as `line:rule_set:Rule`.
#[cfg(test)]
pub(crate) fn test_lint(user: &str, build_upon: bool, formatting: bool, code: &str) -> Vec<String> {
    test_lint_issues(user, build_upon, formatting, code).iter().map(|i| format!("{}:{}:{}", i.line, i.finding.rule_set, i.finding.rule)).collect()
}

#[cfg(test)]
pub(crate) fn test_lint_issues(user: &str, build_upon: bool, formatting: bool, code: &str) -> Vec<Issue> {
    let r = rules(&crate::rules::all(), formatting);
    let user = Config::from_yaml_str(user).unwrap();
    let config = effective_config(Some(user), build_upon, &r.providers, formatting);
    let engine = crate::engine::Engine::new(&r.providers, &config, std::path::Path::new("")).unwrap();
    engine.lint_files(&[("A.kt".to_owned(), code.to_owned())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use std::path::Path;

    use super::test_lint as lint;

    /// Every rule of the 1.23.8 default configs is ported, except the ones 2.0 removed.
    #[test]
    fn unported_rules_are_the_ones_detekt_2_removed() {
        let r = rules(&crate::rules::all(), true);
        let unported: Vec<String> = r.unported.iter().map(|(s, id)| format!("{s}:{id}")).collect();
        assert_eq!(unported, ["style:PreferToOverPairSyntax", "style:UnnecessaryAnnotationUseSiteTarget", "formatting:DiscouragedCommentLocation"]);
    }

    /// The relabeled rules report under their 1.x names (every rule port takes its meta from
    /// the provider).
    #[test]
    fn rules_run_under_their_1x_names() {
        for p in rules(&crate::rules::all(), true).providers {
            let rule = (p.create)(&p.meta, &Config::empty());
            assert_eq!((rule.meta().rule_set, rule.meta().id), (p.meta.rule_set, p.meta.id));
        }
        assert_eq!(lint("", true, false, "private val x = 1\nfun y() = x\n"), ["1:style:MayBeConst"]);
        assert_eq!(lint("style:\n  MayBeConst:\n    active: false\n", true, false, "private val x = 1\nfun y() = x\n"), Vec::<String>::new());
        assert_eq!(lint("", true, false, "\n"), ["1:empty-blocks:EmptyKtFile"]);
    }

    /// A rule disabled under `formatting:` is not run; with `buildUponDefaultConfig` the other
    /// formatting rules keep their 1.23.8 defaults (trailing commas are off in 1.23.8).
    #[test]
    fn formatting_rules_follow_the_1x_config() {
        let code = "fun f() = g(\n    1,\n    2\n)\n\nfun g(a: Int, b: Int) = a  +  b\n";
        assert_eq!(lint("", true, true, code), ["6:formatting:NoMultipleSpaces", "6:formatting:NoMultipleSpaces"]);
        assert!(lint("formatting:\n  NoMultipleSpaces:\n    active: false\n", true, true, code).is_empty());
        // Without the detekt-formatting plugin, no formatting rule runs.
        assert!(lint("", true, false, code).is_empty());
    }

    /// 1.x `threshold` (reported at `>=`) becomes 2.0 `allowed...` (reported at `>`).
    #[test]
    fn thresholds_are_translated() {
        let four = "fun f(a: Boolean, b: Boolean, c: Boolean, d: Boolean) = if (a && b && c && d) 1 else 0\n";
        assert_eq!(lint("", true, false, four), ["1:complexity:ComplexCondition"]);
        assert!(lint("complexity:\n  ComplexCondition:\n    threshold: 5\n", true, false, four).is_empty());
        assert_eq!(lint("complexity:\n  ComplexCondition:\n    active: true\n    threshold: 4\n", false, false, four), ["1:complexity:ComplexCondition"]);
        let r = rules(&crate::rules::all(), false);
        let user = Config::from_yaml_str("complexity:\n  LongParameterList:\n    threshold: 5\n  TooManyFunctions:\n    thresholdInFiles: 3\n").unwrap();
        let c = effective_config(Some(user), true, &r.providers, false).sub("complexity");
        // `functionThreshold`/`constructorThreshold` of the default config win over the
        // deprecated `threshold`.
        assert_eq!(c.sub("LongParameterList").int_or("allowedFunctionParameters", 0), 5);
        assert_eq!(c.sub("LongParameterList").int_or("allowedConstructorParameters", 0), 6);
        assert_eq!(c.sub("TooManyFunctions").int_or("allowedFunctionsPerFile", 0), 2);
        assert_eq!(c.sub("TooManyFunctions").int_or("allowedFunctionsPerClass", 0), 10);
    }

    #[test]
    fn without_build_upon_default_config_only_listed_rules_run() {
        let code = "private val x = 1\nfun y() = x\nfun f(a: Boolean, b: Boolean, c: Boolean, d: Boolean) = if (a && b && c && d) 1 else 0\n";
        assert_eq!(lint("", true, true, code), ["1:style:MayBeConst", "3:complexity:ComplexCondition"]);
        assert_eq!(lint("style:\n  MayBeConst:\n    active: true\n", false, true, code), ["1:style:MayBeConst"]);
    }

    /// The 1.x rule classes' default aliases suppress findings.
    #[test]
    fn default_aliases_of_1x_rules_suppress() {
        assert_eq!(lint("", true, false, "fun F() = Unit\n"), ["1:naming:FunctionNaming"]);
        assert_eq!(lint("", true, false, "@Suppress(\"FunctionName\")\nfun F() = Unit\n"), Vec::<String>::new());
        assert_eq!(lint("", true, false, "@Suppress(\"MayBeConstant\")\nprivate val x = 1\nfun y() = x\n"), Vec::<String>::new());
    }

    /// detekt 1.23.8's `UnusedPrivateProperty` is untyped (and ported as such for 1.x).
    #[test]
    fn untyped_1x_rules_run_without_type_resolution() {
        assert_eq!(lint("", true, false, "fun f() {\n    val unused = 1\n}\n"), ["2:style:UnusedPrivateProperty"]);
    }

    #[test]
    fn unported_active_rules_are_listed() {
        let r = rules(&crate::rules::all(), true);
        let user = Config::from_yaml_str("style:\n  PreferToOverPairSyntax:\n    active: true\n").unwrap();
        let config = effective_config(Some(user), true, &r.providers, true);
        assert_eq!(unported_active_rules(&config, &r.unported), ["style:PreferToOverPairSyntax"]);
        let config = effective_config(None, true, &r.providers, true);
        assert!(unported_active_rules(&config, &r.unported).is_empty());
    }

    #[test]
    fn max_issues_and_weights() {
        let policy = |yaml: &str| FailurePolicy::of(&Config::from_yaml_str(yaml).unwrap().with_fallback(detekt1_default_config(false)));
        assert!(policy("").fails(1));
        assert!(!policy("").fails(0));
        assert!(!policy("build:\n  maxIssues: 3\n").fails(3));
        assert!(policy("build:\n  maxIssues: 3\n").fails(4));
        assert!(!policy("build:\n  maxIssues: -1\n").fails(1000));
        let p = policy("build:\n  weights:\n    style: 0\n    MagicNumber: 2\n");
        let r = rules(&crate::rules::all(), false);
        let config = effective_config(None, true, &r.providers, false);
        let engine = Engine::new(&r.providers, &config, Path::new("")).unwrap();
        let issues = engine.lint_files(&[("A.kt".to_owned(), "fun f(x: Int) = x * 42\n".to_owned())]);
        let rules: Vec<&str> = issues.iter().map(|i| i.finding.rule).collect();
        assert_eq!(rules, ["MagicNumber"]);
        assert_eq!(p.weighted_count(&issues), 2);
    }
}
