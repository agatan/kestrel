package lint

// The detekt 1.x configuration dialect, run on the ported detekt 2.0 rules (detekt1.rs).
//
// Projects on detekt 1.23 (Gradle plugin io.gitlab.arturbosch.detekt) write their config for
// detekt 1.x. Differences to 2.0 that change findings, all taken from the two default
// configurations (detekt1_default_config.yml of v1.23.8 vs default_config.yml of
// 2.0.0-alpha.6), the 2.0 migration guide and the rule sources of both versions:
//   - the default config and the default `active` of rules are 1.23.8's; the ktlint wrapper is
//     the `formatting` rule set of the detekt-formatting plugin (2.0: `ktlint`), whose default
//     config detekt 1.x appends to the core default when the plugin is on the plugin classpath;
//   - renamed and split rules (detekt1Renamed): kestrel runs the 2.0 port under the 1.x id and rule
//     set, so findings, @Suppress, baselines and config lookups use the 1.x names;
//   - rules that exist only in 1.x are not run: UnportedActiveRules lists the active ones;
//   - threshold parameters (detekt1Params): 1.x reports at `>= threshold`, 2.0 at
//     `> allowed...`;
//   - default suppression aliases were in the 1.x rule classes, not in the config
//     (detekt1CodeDefaults);
//   - the build fails when the weighted issue count exceeds build.maxIssues (FailurePolicy),
//     not on severity error.
//
// Rule behaviour differences between the 1.23.8 rules and the ported 2.0 rules are emulated per
// rule (emulatesDetekt1).

import (
	_ "embed"
	"strings"
	"sync"
)

// default-detekt-config.yml of detekt 1.23.8 (a copy of crates/kestrel_lint/src/detekt1's).
//
//go:embed detekt1_default_config.yml
var detekt1DefaultConfigYAML string

// config/config.yml of detekt-formatting 1.23.8.
//
//go:embed detekt1_formatting_config.yml
var detekt1FormattingConfigYAML string

// Detekt1Formatting is the ktlint wrapper's rule set id in 1.x.
const Detekt1Formatting = "formatting"

// IsDetekt1 is whether a detekt version (detekt-cli on the task's detekt classpath) is a 1.x
// release.
func IsDetekt1(version string) bool {
	first, _, _ := strings.Cut(version, ".")
	return first == "1"
}

// detekt1Renamed maps a 1.x rule id to the 2.0 rules it became (same rule set), from the
// migration guide's "Rule renames" and the rules of the two default configs that exist in only
// one of them. The 1.23.8 UnnecessaryAbstractClass reports both "no concrete member" and "no
// abstract member", which 2.0 split; UnusedPrivateMember reports only private functions in 1.23.
var detekt1Renamed = map[string][]string{
	"CommentOverPrivateFunction":      {"DocumentationOverPrivateFunction"},
	"CommentOverPrivateProperty":      {"DocumentationOverPrivateProperty"},
	"EmptyKtFile":                     {"EmptyKotlinFile"},
	"FunctionMaxLength":               {"FunctionNameMaxLength"},
	"FunctionMinLength":               {"FunctionNameMinLength"},
	"MayBeConst":                      {"MayBeConstant"},
	"RedundantVisibilityModifierRule": {"RedundantVisibilityModifier"},
	"SpacingBetweenPackageAndImports": {"SpacingAfterPackageAndImports"},
	"UnnecessaryAbstractClass":        {"AbstractClassCanBeConcreteClass", "AbstractClassCanBeInterface"},
	"UntilInsteadOfRangeTo":           {"RangeUntilInsteadOfRangeTo"},
	"UnusedImports":                   {"UnusedImport"},
	"UnusedPrivateMember":             {"UnusedPrivateFunction"},
}

// detekt1Untyped are 1.x rules without @RequiresTypeResolution whose 2.0 port needs types;
// under a 1.x config the port emulates the untyped 1.23.8 rule.
var detekt1Untyped = map[string]bool{"UnusedPrivateProperty": true}

// detekt1Conv is how a 1.x parameter value becomes the 2.0 one.
type detekt1Conv uint8

const (
	// convMinusOne: 1.x reports at value >= threshold, 2.0 at value > allowed.
	convMinusOne detekt1Conv = iota
	// convSame: same comparison and value.
	convSame
	// convLengthFiveIfTrue: excludeStringsWithLessThan5Characters -> allowedWithLengthLessThan.
	convLengthFiveIfTrue
)

// detekt1Params are (rule, 1.x keys (the first one set wins), 2.0 key, conversion): the
// "Threshold-style configs" of the migration guide, each comparison checked in the rule sources
// of 1.23.8 and 2.0.0-alpha.6 (NestedScopeFunctions and NamedArguments compare with > in both).
var detekt1Params = []struct {
	rule string
	keys []string
	key2 string
	conv detekt1Conv
}{
	{"CognitiveComplexMethod", []string{"threshold"}, "allowedComplexity", convMinusOne},
	{"ComplexCondition", []string{"threshold"}, "allowedConditions", convMinusOne},
	{"ComplexInterface", []string{"threshold"}, "allowedDefinitions", convMinusOne},
	{"CouldBeSequence", []string{"threshold"}, "allowedOperations", convMinusOne},
	{"CyclomaticComplexMethod", []string{"threshold"}, "allowedComplexity", convMinusOne},
	{"LargeClass", []string{"threshold"}, "allowedLines", convMinusOne},
	{"LongMethod", []string{"threshold"}, "allowedLines", convMinusOne},
	// functionThreshold/constructorThreshold fall back to the deprecated threshold.
	{"LongParameterList", []string{"functionThreshold", "threshold"}, "allowedFunctionParameters", convMinusOne},
	{"LongParameterList", []string{"constructorThreshold", "threshold"}, "allowedConstructorParameters", convMinusOne},
	{"MethodOverloading", []string{"threshold"}, "allowedOverloads", convMinusOne},
	{"NamedArguments", []string{"threshold"}, "allowedArguments", convSame},
	{"NestedBlockDepth", []string{"threshold"}, "allowedDepth", convMinusOne},
	{"NestedScopeFunctions", []string{"threshold"}, "allowedDepth", convSame},
	{"StringLiteralDuplication", []string{"threshold"}, "allowedDuplications", convMinusOne},
	{"StringLiteralDuplication", []string{"excludeStringsWithLessThan5Characters"}, "allowedWithLengthLessThan", convLengthFiveIfTrue},
	{"TooManyFunctions", []string{"thresholdInFiles"}, "allowedFunctionsPerFile", convMinusOne},
	{"TooManyFunctions", []string{"thresholdInClasses"}, "allowedFunctionsPerClass", convMinusOne},
	{"TooManyFunctions", []string{"thresholdInInterfaces"}, "allowedFunctionsPerInterface", convMinusOne},
	{"TooManyFunctions", []string{"thresholdInObjects"}, "allowedFunctionsPerObject", convMinusOne},
	{"TooManyFunctions", []string{"thresholdInEnums"}, "allowedFunctionsPerEnum", convMinusOne},
}

// detekt1ListParams are list parameters renamed without a change of meaning (rule, 1.x key,
// 2.0 key).
var detekt1ListParams = [][3]string{{"ForbiddenImport", "imports", "forbiddenImports"}}

// detekt1CodeDefaults are code defaults of the 1.23.8 rules that are not in its default config:
// defaultRuleIdAliases of the rule classes, and options 2.0 added whose 2.0 default differs from
// 1.x's behaviour (CastNullableToNonNullableType of 1.23 considers platform types nullable). The
// root key kestrel-detekt1 is the marker emulatesDetekt1 reads.
const detekt1CodeDefaults = `kestrel-detekt1: true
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
`

// detekt1Rule is a rule of the 1.23.8 default configs.
type detekt1Rule struct {
	ruleSet, id string
	active      bool
}

func mustParseConfig(name, text string) *Config {
	c, err := ParseConfig(text)
	if err != nil {
		panic("embedded " + name + ": " + err.Error())
	}
	return c
}

type detekt1Defaults struct {
	core, formatting      []detekt1Rule
	coreConfig, fmtConfig *Config
	codeDefaults          *Config
}

var detekt1Embedded = sync.OnceValue(func() *detekt1Defaults {
	core := mustParseConfig("detekt1_default_config.yml", detekt1DefaultConfigYAML)
	formatting := mustParseConfig("detekt1_formatting_config.yml", detekt1FormattingConfigYAML)
	code := mustParseConfig("detekt1CodeDefaults", detekt1CodeDefaults)
	return &detekt1Defaults{
		core:         detekt1RulesOf(core),
		formatting:   detekt1RulesOf(formatting),
		coreConfig:   core.WithFallback(code),
		fmtConfig:    core.WithFallback(formatting).WithFallback(code),
		codeDefaults: code,
	}
})

// detekt1RulesOf are the rules of a default config in document order: rule sets and other
// sections share the top level; rules are the capitalized keys.
func detekt1RulesOf(c *Config) []detekt1Rule {
	var out []detekt1Rule
	root := c.layers[0]
	for i, k := range root.Keys {
		rules := root.Values[i]
		if k.Kind != YString || rules.Kind != YMap {
			continue
		}
		for j, id := range rules.Keys {
			rule := rules.Values[j]
			if id.Kind != YString || rule.Kind != YMap || id.Str == "" || id.Str[0] < 'A' || id.Str[0] > 'Z' {
				continue
			}
			a := rule.Get("active")
			out = append(out, detekt1Rule{ruleSet: k.Str, id: id.Str, active: a != nil && a.Kind == YBool && a.Bool})
		}
	}
	return out
}

// Detekt1Rules are the rules kestrel runs for a detekt 1.x task, and the 1.x rules it cannot run.
type Detekt1Rules struct {
	// Providers are the ported 2.0 rules under their 1.x ids, rule sets and default activation.
	Providers []Provider
	// Unported are [rule set, rule] of the 1.23.8 rules without a ported equivalent.
	Unported [][2]string
}

// Detekt1RulesOf maps the detekt 1.23.8 rules (core, and `formatting` when detekt-formatting is
// a plugin of the task) to ported (the 2.0 rule providers).
func Detekt1RulesOf(ported []Provider, formatting bool) Detekt1Rules {
	d := detekt1Embedded()
	all := d.core
	if formatting {
		all = append(append([]detekt1Rule(nil), d.core...), d.formatting...)
	}
	var out Detekt1Rules
	for _, r := range all {
		targets, ok := detekt1Renamed[r.id]
		if !ok {
			targets = []string{r.id}
		}
		set2 := r.ruleSet
		if set2 == Detekt1Formatting {
			set2 = ktlintRuleSet
		}
		found := false
		for _, t := range targets {
			for _, p := range ported {
				if p.Meta.RuleSet != set2 || p.Meta.ID != t {
					continue
				}
				found = true
				m := p.Meta
				m.ID, m.RuleSet, m.ActiveByDefault = r.id, r.ruleSet, r.active
				m.RequiresTypes = p.Meta.RequiresTypes && !detekt1Untyped[r.id]
				out.Providers = append(out.Providers, Provider{Meta: m, Create: p.Create})
			}
		}
		if !found {
			out.Unported = append(out.Unported, [2]string{r.ruleSet, r.id})
		}
	}
	return out
}

// Detekt1DefaultConfig is detekt 1.x's default configuration (with the formatting plugin's when
// formatting).
func Detekt1DefaultConfig(formatting bool) *Config {
	if formatting {
		return detekt1Embedded().fmtConfig
	}
	return detekt1Embedded().coreConfig
}

// Detekt1EffectiveConfig is the effective configuration of a detekt 1.x task, like
// EffectiveConfig with 1.23.8's defaults, plus the parameters of the 2.0 rules translated from
// the 1.x ones. providers are those of Detekt1RulesOf (plus custom rule sets).
func Detekt1EffectiveConfig(user *Config, buildUponDefaultConfig bool, providers []Provider, formatting bool) *Config {
	base := Detekt1DefaultConfig(formatting)
	var config *Config
	switch {
	case user == nil:
		config = withMissingProviders(base, providers)
	case buildUponDefaultConfig:
		config = user.WithFallback(withMissingProviders(base, providers))
	default:
		// Without buildUponDefaultConfig only the rules the user activates run; the rule
		// classes' own defaults (aliases) still apply.
		config = user.WithFallback(activeLayer(providers, func(Provider) bool { return false })).WithFallback(detekt1Embedded().codeDefaults)
	}
	return detekt1TranslatedParams(config, providers).WithFallback(config)
}

// detekt1TranslatedParams is a layer with the 2.0 parameter names of the 1.x parameters set in
// config.
func detekt1TranslatedParams(config *Config, providers []Provider) *Config {
	root := &YAML{Kind: YMap}
	put := func(set, rule, key string, value *YAML) {
		target := yamlChildMap(root, set)
		if rule != "" {
			target = yamlChildMap(target, rule)
		}
		yamlPut(target, key, value)
	}
	seen := map[[2]string]bool{}
	for _, p := range providers {
		k := [2]string{p.Meta.RuleSet, p.Meta.ID}
		if seen[k] {
			continue
		}
		seen[k] = true
		rc := config.Sub(p.Meta.RuleSet).Sub(p.Meta.ID)
		for _, pr := range detekt1Params {
			if pr.rule != p.Meta.ID || rc.Has(pr.key2) {
				continue
			}
			key := ""
			for _, k := range pr.keys {
				if rc.Has(k) {
					key = k
					break
				}
			}
			if key == "" {
				continue
			}
			var v int64
			switch pr.conv {
			case convMinusOne:
				v = rc.Int(key, 0) - 1
			case convSame:
				v = rc.Int(key, 0)
			case convLengthFiveIfTrue:
				if rc.Bool(key, true) {
					v = 5
				}
			}
			put(p.Meta.RuleSet, p.Meta.ID, pr.key2, &YAML{Kind: YInt, Int: v})
		}
		for _, lp := range detekt1ListParams {
			if lp[0] == p.Meta.ID && !rc.Has(lp[2]) {
				if v := rc.Raw(lp[1]); v != nil {
					put(p.Meta.RuleSet, p.Meta.ID, lp[2], v)
				}
			}
		}
	}
	// detekt-formatting 1.x: `android: true` selects the android_studio code style
	// (FormattingRule.computeEditorConfigProperties), otherwise intellij_idea.
	if f := config.Sub(Detekt1Formatting); !f.Has("code_style") {
		style := "intellij_idea"
		if f.Bool("android", false) {
			style = "android_studio"
		}
		put(Detekt1Formatting, "", "code_style", &YAML{Kind: YString, Str: style})
	}
	return &Config{layers: []*YAML{root}}
}

func yamlChildMap(m *YAML, key string) *YAML {
	if i := keyIndex(m, key); i >= 0 {
		return m.Values[i]
	}
	child := &YAML{Kind: YMap}
	m.Keys, m.Values = append(m.Keys, &YAML{Kind: YString, Str: key}), append(m.Values, child)
	return child
}

func yamlPut(m *YAML, key string, v *YAML) {
	if i := keyIndex(m, key); i >= 0 {
		m.Values[i] = v
		return
	}
	m.Keys, m.Values = append(m.Keys, &YAML{Kind: YString, Str: key}), append(m.Values, v)
}

// UnportedActiveRules are the 1.x rules of unported that are active under config, as
// rule_set:Rule.
func UnportedActiveRules(config *Config, unported [][2]string) []string {
	var out []string
	for _, u := range unported {
		s := config.Sub(u[0])
		if s.Bool("active", true) && s.Sub(u[1]).Bool("active", false) {
			out = append(out, u[0]+":"+u[1])
		}
	}
	return out
}

// FailurePolicy is detekt 1.x's build failure (MaxIssueCheck,
// getOrComputeWeightedAmountOfIssues): the sum of the issues' weights (build.weights.<rule>,
// else build.weights.<rule set>, else 1; auto-corrected issues only count unless
// build.excludeCorrectable) exceeds build.maxIssues (unset or 0: no issue allowed, negative: any
// number).
type FailurePolicy struct {
	maxIssues          int64 // < 0: unlimited
	excludeCorrectable bool
	weights            *Config
}

// FailurePolicyOf reads the build section of config.
func FailurePolicyOf(config *Config) FailurePolicy {
	b := config.Sub("build")
	return FailurePolicy{maxIssues: b.Int("maxIssues", 0), excludeCorrectable: b.Bool("excludeCorrectable", false), weights: b.Sub("weights")}
}

// WeightedCount is the weighted number of issues.
func (p FailurePolicy) WeightedCount(issues []Issue) uint64 {
	var n uint64
	for i := range issues {
		if p.excludeCorrectable && issues[i].AutoCorrected {
			continue
		}
		n += uint64(max(p.weights.Int(issues[i].Rule, p.weights.Int(issues[i].RuleSet, 1)), 0))
	}
	return n
}

// Fails is whether weightedCount fails the build.
func (p FailurePolicy) Fails(weightedCount uint64) bool {
	return p.maxIssues >= 0 && weightedCount > uint64(p.maxIssues)
}
