package lint

import (
	"errors"
	"fmt"
	"os"
)

// ProjectConfigName names the project's kestrel configuration file (ProjectConfig) in messages:
// detekt rule overrides (`kestrel check`) and the kestrel options of ProjectSettings.
const ProjectConfigName = ConfigDir + "/" + configFile

// ProjectSettings are the kestrel options of .kestrel/config.yml (not rule configuration).
type ProjectSettings struct {
	// BuiltinRules are the built-in rules that run (`builtinRules`: a list of presets, rule sets
	// and rules, or true for all, false for none; default none: custom rules only).
	BuiltinRules BuiltinRules
	// FailOnStaleBaseline: baseline entries that suppressed no finding fail the run
	// (`failOnStaleBaseline`, default false; --fail-on-stale-baseline).
	FailOnStaleBaseline bool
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
			err = fmt.Errorf("must be a list of presets (all, detekt, ktlint), rule sets and ruleSet:RuleId, or true/false")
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
	return s, nil
}

// LoadProjectSettings reads the kestrel options of the configuration file at path; a missing file is the
// defaults.
func LoadProjectSettings(path string) (ProjectSettings, error) {
	text, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return ProjectSettings{}, nil
	}
	if err != nil {
		return ProjectSettings{}, err
	}
	cfg, err := ParseConfig(string(text))
	if err != nil {
		return ProjectSettings{}, fmt.Errorf("%s: %w", path, err)
	}
	s, err := ProjectSettingsOf(cfg)
	if err != nil {
		return s, fmt.Errorf("%s: %w", path, err)
	}
	return s, nil
}
