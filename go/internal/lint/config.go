package lint

import (
	"fmt"
	"strconv"
	"strings"
)

// Config is a (possibly layered) detekt configuration node, the port of config.rs: detekt's
// YamlConfig and CompositeConfig. Layers go from highest to lowest priority and all stand for
// the same logical path.
type Config struct {
	layers []*YAML
	parent *Config
}

// ParseConfig parses a detekt.yml (its root must be a mapping or empty).
func ParseConfig(text string) (*Config, error) {
	doc, err := ParseYAML(text)
	if err != nil {
		return nil, err
	}
	switch doc.Kind {
	case YMap, YNull:
		return &Config{layers: []*YAML{doc}}, nil
	}
	return nil, fmt.Errorf("config root must be a mapping")
}

// WithFallback is CompositeConfig(lookFirst = c, lookSecond = fallback).
func (c *Config) WithFallback(fallback *Config) *Config {
	layers := make([]*YAML, 0, len(c.layers)+len(fallback.layers))
	return &Config{layers: append(append(layers, c.layers...), fallback.layers...)}
}

func present(y *YAML) bool { return y != nil && y.Kind != YNull }

// Sub is subConfig(key): the layers with a non-null value at key.
func (c *Config) Sub(key string) *Config {
	var layers []*YAML
	for _, l := range c.layers {
		if v := l.Get(key); present(v) {
			layers = append(layers, v)
		}
	}
	return &Config{layers: layers, parent: c}
}

// Parent is the config this one was obtained from with Sub (detekt Config.parent).
func (c *Config) Parent() *Config { return c.parent }

// Raw is the value of key in the highest layer that has one (nil: none).
func (c *Config) Raw(key string) *YAML {
	for _, l := range c.layers {
		if v := l.Get(key); present(v) {
			return v
		}
	}
	return nil
}

func (c *Config) Has(key string) bool { return c.Raw(key) != nil }

func (c *Config) Bool(key string, def bool) bool {
	switch v := c.Raw(key); {
	case v == nil:
	case v.Kind == YBool:
		return v.Bool
	case v.Kind == YString:
		// Rust's str::parse::<bool>.
		switch v.Str {
		case "true":
			return true
		case "false":
			return false
		}
	}
	return def
}

func (c *Config) Int(key string, def int64) int64 {
	switch v := c.Raw(key); {
	case v == nil:
	case v.Kind == YInt:
		return v.Int
	case v.Kind == YString:
		if i, err := strconv.ParseInt(v.Str, 10, 64); err == nil {
			return i
		}
	}
	return def
}

// String is str_or: strings, and integers, booleans and reals in their text form.
func (c *Config) String(key, def string) string {
	if s, ok := scalarString(c.Raw(key)); ok {
		return s
	}
	return def
}

func scalarString(v *YAML) (string, bool) {
	if v == nil {
		return "", false
	}
	switch v.Kind {
	case YString, YReal:
		return v.Str, true
	case YInt:
		return strconv.FormatInt(v.Int, 10), true
	case YBool:
		return strconv.FormatBool(v.Bool), true
	}
	return "", false
}

// StringList is a list of strings (and integers); detekt also accepts a comma separated string.
func (c *Config) StringList(key string, def []string) []string {
	v := c.Raw(key)
	switch {
	case v == nil:
	case v.Kind == YSeq:
		out := []string{}
		for _, y := range v.Seq {
			switch y.Kind {
			case YString:
				out = append(out, y.Str)
			case YInt:
				out = append(out, strconv.FormatInt(y.Int, 10))
			}
		}
		return out
	case v.Kind == YString:
		out := []string{}
		for _, x := range strings.Split(v.Str, ",") {
			if x = strings.TrimSpace(x); x != "" {
				out = append(out, x)
			}
		}
		return out
	}
	return def
}

// Keys are the string keys present in any layer, in first-seen order.
func (c *Config) Keys() []string {
	var out []string
	seen := map[string]bool{}
	for _, l := range c.layers {
		if l.Kind != YMap {
			continue
		}
		for _, k := range l.Keys {
			if k.Kind == YString && !seen[k.Str] {
				seen[k.Str] = true
				out = append(out, k.Str)
			}
		}
	}
	return out
}
