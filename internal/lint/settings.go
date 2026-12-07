package lint

import (
	"errors"
	"fmt"
	"os"
	"regexp"
	"slices"
)

// ProjectConfigName names the project's kestrel configuration file (ProjectConfig) in messages:
// detekt rule overrides (`kestrel check`) and the kestrel options of ProjectSettings.
const ProjectConfigName = ConfigDir + "/" + configFile

// ProjectSettings are the kestrel options of .kestrel/config.yml (not rule configuration).
type ProjectSettings struct {
	// BuiltinRules are the built-in rules that run (`builtinRules`: a list of presets, rule sets
	// and rules, or true for all, false for none; default none: custom rules only). A dialect
	// preset (detekt-2.0-alpha.7) also selects DetektVersion.
	BuiltinRules BuiltinRules
	// FailOnStaleBaseline: baseline entries that suppressed no finding fail the run
	// (`failOnStaleBaseline`, default false; --fail-on-stale-baseline).
	FailOnStaleBaseline bool
	// DetektVersion is the detekt release whose config dialect the rule configuration is read in:
	// the dialect preset of builtinRules, else the legacy `detektVersion` key (1.23.8,
	// 2.0.0-alpha.7); "": the model's version under `kestrel check`, else 2.0.0-alpha.6.
	DetektVersion string
}

// detektVersionPattern: a detekt 1.x or 2.x release, as detektVersion and --detekt-version take it.
var detektVersionPattern = regexp.MustCompile(`^[12]\.[0-9A-Za-z.\-]+$`)

// ValidDetektVersion reports a detekt version kestrel has no config dialect for.
func ValidDetektVersion(v string) error {
	if !detektVersionPattern.MatchString(v) {
		return fmt.Errorf("detekt version %q: expected a 1.x or 2.x release (1.23.8, 2.0.0-alpha.6, 2.0.0-alpha.7)", v)
	}
	return nil
}

// ProjectSettingsOf reads the kestrel options of a parsed .kestrel/config.yml (nil: none). A value of the
// wrong type is an error, never the default.
func ProjectSettingsOf(cfg *Config) (ProjectSettings, error) {
	var s ProjectSettings
	if cfg == nil {
		return s, nil
	}
	if v := cfg.Raw("builtinRules"); v != nil {
		var err error
		switch v.Kind {
		case YBool:
			if v.Bool {
				s.BuiltinRules = AllBuiltinRules
			}
		case YString:
			s.BuiltinRules, err = ParseBuiltinRules(v.Str)
		case YSeq:
			var entries []string
			if entries, err = yamlStringList(v, "builtinRules"); err == nil {
				s.BuiltinRules, err = NewBuiltinRules(entries)
			}
		default:
			err = fmt.Errorf("must be a list of presets (all, detekt, detekt-2.0-alpha.7, ktlint, ...), rule sets and ruleSet:RuleId, or true/false")
		}
		if err != nil {
			return s, fmt.Errorf("builtinRules: %w", err)
		}
	}
	if v := cfg.Raw("failOnStaleBaseline"); v != nil {
		if v.Kind != YBool {
			return s, fmt.Errorf("failOnStaleBaseline must be true or false")
		}
		s.FailOnStaleBaseline = v.Bool
	}
	if v := cfg.Raw("detektVersion"); v != nil {
		str, ok := scalarString(v)
		if !ok || v.Kind == YBool {
			return s, fmt.Errorf("detektVersion must be a detekt version (1.23.8, 2.0.0-alpha.7)")
		}
		if err := ValidDetektVersion(str); err != nil {
			return s, fmt.Errorf("detektVersion: %w", err)
		}
		if p := s.BuiltinRules.DetektVersion(); p != "" && DialectPreset(p) != DialectPreset(str) {
			return s, fmt.Errorf("detektVersion: %s selects a different dialect than %s of builtinRules; remove detektVersion (legacy)", str, DialectPreset(p))
		}
		s.DetektVersion = str
	}
	if p := s.BuiltinRules.DetektVersion(); p != "" {
		s.DetektVersion = p
	}
	return s, nil
}

// ProjectFile is the project's .kestrel/config.yml (or kestrel.yml), parsed once for `kestrel check`
// and `kestrel lint`: the kestrel options, and rule configuration in detekt's format that
// overrides the detekt config (rules switched on or off, parameters, for kestrel only).
type ProjectFile struct {
	// Path is the file (ProjectConfig); Text is its content (nil: no file).
	Path string
	Text []byte
	// Config is the parsed file (nil: no file).
	Config   *Config
	Settings ProjectSettings
	// excludes are the files kestrel does not lint (`excludes`: globs relative to the project root).
	excludes []*Glob
}

// LoadProjectFile reads the project file of the project at root; a missing file is the defaults.
func LoadProjectFile(root string) (*ProjectFile, error) {
	pf := &ProjectFile{Path: ProjectConfig(root)}
	text, err := os.ReadFile(pf.Path)
	if errors.Is(err, os.ErrNotExist) {
		return pf, nil
	}
	if err != nil {
		return nil, err
	}
	cfg, err := ParseConfig(string(text))
	if err != nil {
		return nil, fmt.Errorf("%s: %w", pf.Path, err)
	}
	if pf.Settings, err = ProjectSettingsOf(cfg); err != nil {
		return nil, fmt.Errorf("%s: %w", pf.Path, err)
	}
	for _, g := range cfg.StringList("excludes", nil) {
		glob, err := NewGlob(g)
		if err != nil {
			return nil, fmt.Errorf("%s: excludes: %w", pf.Path, err)
		}
		pf.excludes = append(pf.excludes, glob)
	}
	pf.Text, pf.Config = text, cfg
	return pf, nil
}

// Over is the rule configuration user (nil: none) with the project file's on top.
func (pf *ProjectFile) Over(user *Config) *Config {
	switch {
	case pf.Config == nil:
		return user
	case user == nil:
		return pf.Config
	}
	return pf.Config.WithFallback(user)
}

// HasExcludes: `excludes` lists files.
func (pf *ProjectFile) HasExcludes() bool { return len(pf.excludes) > 0 }

// Excluded: the file at rel (relative to the project root, `/`-separated) is in `excludes`.
func (pf *ProjectFile) Excluded(rel string) bool {
	return slices.ContainsFunc(pf.excludes, func(g *Glob) bool { return g.Matches(rel) })
}
