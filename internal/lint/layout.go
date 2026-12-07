package lint

import (
	"os"
	"path/filepath"
	"slices"
)

// The project's kestrel files live in ConfigDir at the project root: config.yml (ProjectConfig),
// rules.yml (CustomRulesFiles) and baseline.json (DefaultBaseline). The files of earlier releases at
// the root (kestrel.yml, kestrel-rules.yml) are read when the .kestrel/ file is absent.
const ConfigDir = ".kestrel"

const (
	configFile       = "config.yml"
	rulesFile        = "rules.yml"
	baselineFile     = "baseline.json"
	legacyConfigFile = "kestrel.yml"
)

// ProjectRulesName and DefaultBaselineName name the project's rules file and default baseline
// in messages.
const (
	ProjectRulesName    = ConfigDir + "/" + rulesFile
	DefaultBaselineName = ConfigDir + "/" + baselineFile
)

// ProjectConfig is the project's kestrel configuration file: .kestrel/config.yml, else
// kestrel.yml at the root. When neither exists it is the .kestrel/config.yml path (a missing
// file: no configuration).
func ProjectConfig(root string) string {
	standard, legacy := filepath.Join(root, ConfigDir, configFile), filepath.Join(root, legacyConfigFile)
	if !isRegular(standard) && isRegular(legacy) {
		return legacy
	}
	return standard
}

// DefaultBaseline is the baseline used when none is given (--baseline): .kestrel/baseline.json
// when it exists, else "".
func DefaultBaseline(root string) string {
	if p := filepath.Join(root, ConfigDir, baselineFile); isRegular(p) {
		return p
	}
	return ""
}

// CustomRulesFiles are the rules files of a project at root whose linted detekt tasks use the
// config files configs: .kestrel/rules.yml applies to every task; kestrel-rules.yml applies to
// the tasks whose config file it sits next to (at the root only without .kestrel/rules.yml).
// Only existing files are listed, each once, in that order.
func CustomRulesFiles(root string, configs []string) []string {
	var files []string
	add := func(f string) {
		if isRegular(f) && !slices.Contains(files, f) {
			files = append(files, f)
		}
	}
	standard := filepath.Join(root, ConfigDir, rulesFile)
	add(standard)
	for _, c := range configs {
		dir := filepath.Dir(c)
		if filepath.Clean(dir) != filepath.Clean(root) {
			add(filepath.Join(dir, CustomRulesFileName))
		} else if !isRegular(standard) {
			add(filepath.Join(root, CustomRulesFileName))
		}
	}
	return files
}

func isRegular(p string) bool {
	info, err := os.Stat(p)
	return err == nil && info.Mode().IsRegular()
}
