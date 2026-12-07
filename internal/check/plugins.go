package check

// detekt plugins (detektPlugins(...) jars) whose rules kestrel does not run: the port of
// crates/kestrel/src/plugin_rules.rs.
//
// kestrel cannot load JVM rule sets. Their rules have to be ported as custom rules
// (kestrel-rules.yml); a rule that is active in the configuration but not provided by kestrel would
// otherwise silently report nothing. This lists such rules so that `kestrel check` warns.

import (
	"errors"
	"fmt"
	"io"
	"path/filepath"
	"slices"
	"strings"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/zip"
	"github.com/agatan/kestrel/internal/lint"
)

var ruleSetProviderServices = []string{"META-INF/services/dev.detekt.api.RuleSetProvider", "META-INF/services/io.gitlab.arturbosch.detekt.api.RuleSetProvider"}

var ruleBaseClasses = []string{"dev/detekt/api/Rule", "io/gitlab/arturbosch/detekt/api/Rule"}

const accAbstract = 0x0400

// pluginRules is a third-party detekt plugin: its concrete rule classes and its bundled default
// config.
type pluginRules struct {
	jar string
	// rules are simple class names, which detekt uses as rule ids (Rule.ruleName default).
	rules []string
	// defaultConfig is config/config.yml of the plugin (detekt merges it below the user
	// configuration).
	defaultConfig *lint.Config
}

// readPlugin reads jar if it provides detekt rule sets and is not part of detekt itself (whose
// rules kestrel implements natively); nil for other jars.
func readPlugin(jar string) (*pluginRules, error) {
	// detekt's own rule artifacts (detekt-rules-*, detekt-formatting), implemented natively.
	if name := filepath.Base(jar); strings.HasPrefix(name, "detekt-rules-") || strings.HasPrefix(name, "detekt-formatting") {
		return nil, nil
	}
	fail := func(err error) (*pluginRules, error) { return nil, fmt.Errorf("%s: %w", jar, err) }
	archive, err := zip.Open(jar, zip.DefaultRelease)
	if err != nil {
		return fail(err)
	}
	defer archive.Close()
	var buf zip.Buffer
	provides := false
	for _, s := range ruleSetProviderServices {
		_, ok, err := archive.Read(s, &buf)
		if err != nil {
			return fail(err)
		}
		provides = provides || ok
	}
	if !provides {
		return nil, nil
	}
	type classInfo struct {
		super    string
		hasSuper bool
		abstract bool
	}
	classes := map[string]classInfo{}
	var readErr error
	archive.Index().Files(func(name string, payload uint32) bool {
		if !strings.HasSuffix(name, ".class") {
			return true
		}
		data, err := archive.ReadEntry(payload, name, &buf)
		if err != nil {
			readErr = err
			return false
		}
		c, err := classfile.Parse(data)
		if err != nil {
			readErr = fmt.Errorf("%s: %w", name, err)
			return false
		}
		super, hasSuper := c.SuperClass.V, c.SuperClass.Set
		classes[strings.Clone(c.ThisClass)] = classInfo{strings.Clone(super), hasSuper, c.AccessFlags&accAbstract != 0}
		return true
	})
	if readErr != nil {
		return fail(readErr)
	}
	isRule := func(name string) bool {
		c := classes[name]
		for cur, ok := c.super, c.hasSuper; ok; {
			if slices.Contains(ruleBaseClasses, cur) {
				return true
			}
			next, found := classes[cur]
			cur, ok = next.super, found && next.hasSuper
		}
		return false
	}
	p := &pluginRules{jar: jar}
	for name, c := range classes {
		if !c.abstract && isRule(name) {
			simple := name[strings.LastIndexAny(name, "/$")+1:]
			if !slices.Contains(p.rules, simple) {
				p.rules = append(p.rules, simple)
			}
		}
	}
	slices.Sort(p.rules)
	data, ok, err := archive.Read("config/config.yml", &buf)
	if err != nil {
		return fail(err)
	}
	text := ""
	if ok {
		if !utf8.Valid(data) {
			return fail(errors.New("config/config.yml: invalid UTF-8"))
		}
		text = string(data)
	}
	if p.defaultConfig, err = lint.ParseConfig(text); err != nil {
		return fail(fmt.Errorf("config/config.yml: %w", err))
	}
	return p, nil
}

// unimplementedActiveRules are the rules of plugin that are active under config (with the
// plugin's default config below it) but not in implemented.
func unimplementedActiveRules(p *pluginRules, config *lint.Config, implemented map[string]bool) []string {
	effective := config.WithFallback(p.defaultConfig)
	ruleSets := effective.Keys()
	var out []string
	for _, r := range p.rules {
		if implemented[r] {
			continue
		}
		// detekt rules are inactive unless their config (or the plugin's default) says so.
		for _, rs := range ruleSets {
			set := effective.Sub(rs)
			if set.Has(r) && set.Bool("active", true) && set.Sub(r).Bool("active", false) {
				out = append(out, r)
				break
			}
		}
	}
	return out
}

// warnPlugins prints one warning per plugin jar (in path order).
func warnPlugins(missing map[string][]string, stderr io.Writer) {
	jars := make([]string, 0, len(missing))
	for j := range missing {
		jars = append(jars, j)
	}
	slices.Sort(jars)
	for _, jar := range jars {
		rules := slices.Compact(slices.Sorted(slices.Values(missing[jar])))
		if len(rules) == 0 {
			continue
		}
		fmt.Fprintf(stderr, "warning: detekt plugin %s: %d active rules are not implemented by kestrel and are not checked: %s (port them as custom rules in kestrel-rules.yml, or deactivate them in kestrel.yml)\n",
			filepath.Base(jar), len(rules), strings.Join(rules, ", "))
	}
}
