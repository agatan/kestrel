package resolver

// The compiler plugin registry of a session (plugins/mod.rs: FirExtensionService). The
// plugin emulations (kotlinx.serialization, all-open, no-arg) are ported in a later part;
// until then a session has no plugins, as the Rust port without plugin configuration.

import "github.com/agatan/ktrs/go/internal/sema"

// PluginConfig is the compiler plugin configuration of a compilation.
type PluginConfig struct {
	// Serialization: kotlinx.serialization is on the plugin classpath.
	Serialization bool
	// AllOpenAnnotations are the all-open annotations (the plugin is registered only when
	// non-empty).
	AllOpenAnnotations []sema.FqName
	// NoArgAnnotations are the no-arg annotations, likewise.
	NoArgAnnotations []sema.FqName
}

// SessionPlugins are the compiler plugin extensions registered for a compilation.
type SessionPlugins struct {
	Config PluginConfig
}

// Enabled: some plugin is configured.
func (p *SessionPlugins) Enabled() bool {
	return p.Config.Serialization || len(p.Config.AllOpenAnnotations) > 0 || len(p.Config.NoArgAnnotations) > 0
}
