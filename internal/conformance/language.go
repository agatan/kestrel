package conformance

// Language settings of the upstream diagnostic test runners (the port of
// crates/kestrel_resolve/tests/common/language.rs): LanguageVersion.LATEST_STABLE (2.4) with the
// test's `// LANGUAGE: +A -B` directives applied.

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/project"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// upstreamFeature is a LanguageFeature entry of the Kotlin checkout.
type upstreamFeature struct {
	// since is sinceVersion (nil: enabled only explicitly).
	since *ts.LanguageVersion
}

// enabledByDefault in the stable configuration.
func (f upstreamFeature) enabledByDefault() bool {
	return f.since != nil && f.since.AtMost(ts.LatestStable)
}

// upstreamFeatures reads the LanguageFeature entries of the Kotlin checkout
// (core/language.version-settings/.../LanguageVersionSettings.kt) by name.
func upstreamFeatures(repo string) (map[string]upstreamFeature, error) {
	path := filepath.Join(repo, "core/language.version-settings/src/org/jetbrains/kotlin/config/LanguageVersionSettings.kt")
	b, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}
	text := string(b)
	start := strings.Index(text, "enum class LanguageFeature(")
	end := strings.Index(text, "enum class LanguageVersion(")
	if start < 0 || end < start {
		return nil, fmt.Errorf("%s: no LanguageFeature enum", path)
	}
	out := map[string]upstreamFeature{}
	for _, line := range strings.Split(text[start:end], "\n") {
		rest, ok := strings.CutPrefix(line, "    ")
		if !ok {
			continue
		}
		paren := strings.IndexByte(rest, '(')
		if paren < 0 {
			continue
		}
		name := rest[:paren]
		if name == "" || !(name[0] >= 'A' && name[0] <= 'Z') || strings.IndexFunc(name, func(r rune) bool {
			return !(r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' || r >= '0' && r <= '9' || r == '_')
		}) >= 0 {
			continue
		}
		args := rest[paren+1:]
		since, _, _ := strings.Cut(args, ",")
		since = strings.TrimPrefix(strings.TrimSpace(since), "sinceVersion = ")
		f := upstreamFeature{}
		if v, ok := strings.CutPrefix(since, "KOTLIN_"); ok {
			ma, mi, ok := strings.Cut(v, "_")
			major, err1 := strconv.Atoi(ma)
			minor, err2 := strconv.Atoi(mi)
			if !ok || err1 != nil || err2 != nil {
				return nil, fmt.Errorf("%s: sinceVersion %q", name, since)
			}
			f.since = &ts.LanguageVersion{Major: uint8(major), Minor: uint8(minor)}
		} else if since != "null" {
			return nil, fmt.Errorf("%s: unexpected sinceVersion %q", name, since)
		}
		out[name] = f
	}
	return out, nil
}

// unimplementedFeatures are experimental features kestrel names (a checker asks for them, e.g. for
// UNSUPPORTED_FEATURE or a deprecation's error half) but whose resolution it does not
// implement: a test that turns one on cannot be reproduced. The Rust suite's set (its
// LanguageFeature::ALL lacks the last seven), so that both suites score the same tests.
var unimplementedFeatures = []string{"ContextSensitiveResolutionUsingExpectedType", "EagerLambdaAnalysis", "ExplicitContextArguments",
	"CollectionLiterals", "CompanionBlocksAndExtensions", "FixedUninitializedEnumCompanionCheck",
	"ForbidAnnotationsTypeArgumentsAndParenthesesForPackageQualifier", "IntrinsicConstEvaluation", "NameBasedDestructuring",
	"ProperUninitializedEnumEntryAccessAnalysis"}

// modeled: a feature kestrel implements (a ts.LanguageFeature).
func modeled(name string) bool {
	_, ok := ts.LanguageFeatureNamed(name)
	return ok && !slices.Contains(unimplementedFeatures, name)
}

// skipError is a reason a case is not scored.
type skipError string

func (s skipError) Error() string { return string(s) }

// applyLanguageDirective applies `+A -B`: a toggle that changes a feature kestrel does not model
// cannot be reproduced.
func applyLanguageDirective(s *resolver.LanguageVersionSettings, directive string, features map[string]upstreamFeature) error {
	for _, token := range strings.FieldsFunc(directive, func(r rune) bool { return r == ' ' || r == '\t' || r == ',' || r == '\n' }) {
		var on bool
		switch token[0] {
		case '+':
			on = true
		case '-':
		default:
			return skipError("malformed LANGUAGE directive")
		}
		name := token[1:]
		f, ok := features[name]
		if !ok {
			return skipError("unknown language feature")
		}
		if on != f.enabledByDefault() && !modeled(name) {
			return skipError("unmodeled language feature")
		}
		if s.ExplicitFeatures == nil {
			s.ExplicitFeatures = map[string]bool{}
		}
		s.ExplicitFeatures[name] = on
	}
	return nil
}

// caseSettings: LATEST_STABLE with every LANGUAGE directive and PROGRESSIVE_MODE applied, and
// LANGUAGE_FEATURE_TOGGLED's feature enabled.
func caseSettings(directives [][2]string, features map[string]upstreamFeature) (resolver.LanguageVersionSettings, error) {
	s := resolver.DefaultLanguageVersionSettings()
	s.LanguageVersion = ts.LatestStable
	for _, d := range directives {
		switch d[0] {
		case "LANGUAGE":
			if err := applyLanguageDirective(&s, d[1], features); err != nil {
				return s, err
			}
		case "LANGUAGE_FEATURE_TOGGLED":
			if err := applyLanguageDirective(&s, "+"+strings.TrimSpace(d[1]), features); err != nil {
				return s, err
			}
		case "PROGRESSIVE_MODE":
			toggles, ok := project.FlagLanguageFeatures("-progressive")
			if !ok {
				return s, fmt.Errorf("the kotlinc feature dump has no -progressive row")
			}
			if s.ExplicitFeatures == nil {
				s.ExplicitFeatures = map[string]bool{}
			}
			for _, t := range toggles {
				s.ExplicitFeatures[t.Name] = t.On
			}
		}
	}
	return s, nil
}
