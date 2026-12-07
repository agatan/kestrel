package lint

// Shared plumbing of the ktlint wrapper rules (rules/ktlint/common.rs): the settings detekt's
// KtlintRule passes to ktlint (code style, indent config, max line length), the emit
// translation and a before/after traversal. Partly derived from detekt-rules-ktlint-wrapper
// (Copyright detekt contributors; Apache License 2.0) and ktlint's IndentConfig.kt and
// ASTNodeExtension.kt (Copyright 2019-2026 Pinterest, Inc., Copyright 2016-2019 Stanley Shyiko;
// MIT License). Modified: translated to Rust, then to Go.
//
// The wrapper does not read .editorconfig files: every ktlint editorconfig property a rule uses
// comes from the detekt rule config or takes ktlint's default for the configured code style.

import (
	"math"
	"strings"
	"unicode"
	"unicode/utf8"

	. "github.com/agatan/kestrel/internal/syntax"
)

// ktlintRuleSet is the ktlint wrapper's rule set id (detekt 2.0; 1.x: Detekt1Formatting).
const ktlintRuleSet = "ktlint"

type codeStyle uint8

const (
	styleAndroidStudio codeStyle = iota
	styleIntellijIdea
	styleKtlintOfficial
)

func parseCodeStyle(s string) codeStyle {
	switch strings.ToLower(s) {
	case "android_studio":
		return styleAndroidStudio
	case "intellij_idea":
		return styleIntellijIdea
	}
	return styleKtlintOfficial
}

// ruleOrRuleSetStr is a wrapper setting looked up on the rule config, then on the rule set's.
func ruleOrRuleSetStr(cfg *Config, key, def string) string {
	if cfg.Has(key) {
		return cfg.String(key, def)
	}
	if p := cfg.Parent(); p != nil {
		return p.String(key, def)
	}
	return def
}

// ktCodeStyle is KtlintRule.codeStyle (default intellij_idea).
func ktCodeStyle(cfg *Config) codeStyle {
	return parseCodeStyle(ruleOrRuleSetStr(cfg, "code_style", "intellij_idea"))
}

// isAndroid: the rule set's code_style is android_studio (configWithAndroidVariants).
func isAndroid(cfg *Config) bool {
	p := cfg.Parent()
	return p != nil && p.String("code_style", "") == "android_studio"
}

func intWithAndroidVariant(cfg *Config, key string, def, androidDef int64) int64 {
	if isAndroid(cfg) {
		def = androidDef
	}
	return cfg.Int(key, def)
}

func boolWithAndroidVariant(cfg *Config, key string, def, androidDef bool) bool {
	if isAndroid(cfg) {
		def = androidDef
	}
	return cfg.Bool(key, def)
}

// maxLineLengthOff is MAX_LINE_LENGTH_PROPERTY_OFF.
const maxLineLengthOff = math.MaxInt32

// ktMaxLineLength is EditorConfig.maxLineLength() with the wrapper's value (default 120, 100 for
// android_studio); non-positive means off.
func ktMaxLineLength(cfg *Config) int {
	v := intWithAndroidVariant(cfg, "maxLineLength", 120, 100)
	if v <= 0 || v >= math.MaxInt32 {
		return maxLineLengthOff
	}
	return int(v)
}

func ktIndentSize(cfg *Config) int {
	v := cfg.Int("indentSize", 4)
	if v <= 0 {
		return 4
	}
	return int(v)
}

// indentConfig is ktlint's IndentConfig.
type indentConfig struct {
	tab      bool
	tabWidth int
	indent   string
}

func newIndentConfig(tab bool, tabWidth int) *indentConfig {
	ind := strings.Repeat(" ", tabWidth)
	if tab {
		ind = "\t"
	}
	return &indentConfig{tab: tab, tabWidth: tabWidth, indent: ind}
}

// indentConfigFrom reads indentStyle (rule, then rule set; default space) and indentSize.
func indentConfigFrom(cfg *Config) *indentConfig {
	return newIndentConfig(strings.ToLower(ruleOrRuleSetStr(cfg, "indentStyle", "space")) == "tab", ktIndentSize(cfg))
}

// childIndentOf is "\n" + node indent + one level.
func (c *indentConfig) childIndentOf(t *Tree, n NodeID) string { return t.KtIndent(n) + c.indent }

func (c *indentConfig) siblingIndentOf(t *Tree, n NodeID) string {
	return c.parentIndentOf(t, n) + c.indent
}

func (c *indentConfig) parentIndentOf(t *Tree, n NodeID) string {
	p, _ := t.ParentOK(n)
	return t.KtIndent(p)
}

func afterLastNewline(text string) string {
	if i := strings.LastIndexByte(text, '\n'); i >= 0 {
		return text[i+1:]
	}
	return text
}

// toNormalizedIndent is toNormalizedIndent(text).
func (c *indentConfig) toNormalizedIndent(text string) string {
	ind := afterLastNewline(text)
	if c.tab {
		return strings.Repeat("\t", c.indentLevelFrom(ind))
	}
	return strings.ReplaceAll(ind, "\t", strings.Repeat(" ", c.tabWidth))
}

// indentLevelFrom is indentLevelFrom(text).
func (c *indentConfig) indentLevelFrom(text string) int {
	spaces := 0
	for _, r := range afterLastNewline(text) {
		if r == '\t' {
			spaces += c.tabWidth
		} else {
			spaces++
		}
	}
	return spaces / c.tabWidth
}

func (c *indentConfig) unexpectedIndentChar() byte {
	if c.tab {
		return ' '
	}
	return '\t'
}

func (c *indentConfig) containsUnexpectedIndentChar(text string) bool {
	return strings.IndexByte(text, c.unexpectedIndentChar()) >= 0
}

func (c *indentConfig) indexOfFirstUnexpectedIndentChar(text string) int {
	return strings.IndexByte(text, c.unexpectedIndentChar())
}

func (c *indentConfig) unexpectedIndentCharDescription() string {
	if c.tab {
		return "space"
	}
	return "tab"
}

// floorCharBoundary maps an offset inside a multi-byte character (ktlint offsets are UTF-16
// based) to the start of that character.
func floorCharBoundary(text string, offset uint32) uint32 {
	o := min(int(offset), len(text))
	for o > 0 && o < len(text) && !utf8.RuneStart(text[o]) {
		o--
	}
	return uint32(o)
}

func charEnd(text string, offset uint32) uint32 {
	o := int(offset)
	if o >= len(text) {
		return uint32(min(o, len(text)))
	}
	_, n := utf8.DecodeRuneInString(text[o:])
	return uint32(o + n)
}

// emit is detekt's KtlintRule.emitFinding for a ktlint emit(offset, message, false) made while
// visiting node: the finding's entity is node, its location offset.
func (c *FileContext) emit(node NodeID, offset uint32, message string) {
	text := c.Tree.Str(RootNode)
	o := floorCharBoundary(text, offset)
	c.ReportRange(node, o, charEnd(text, o), message)
}

// emitFix is emit with an autocorrection; fix is only evaluated when autocorrecting.
func (c *FileContext) emitFix(node NodeID, offset uint32, message string, fix func() []Edit) {
	text := c.Tree.Str(RootNode)
	o := floorCharBoundary(text, offset)
	var edits []Edit
	if c.Autocorrect {
		edits = fix()
	}
	c.ReportWithFix(node, o, charEnd(text, o), message, edits)
}

func replaceEdit(t *Tree, n NodeID, text string) Edit {
	return Edit{Start: t.Start(n), End: t.End(n), Replacement: text}
}

func removeEdit(t *Tree, n NodeID) Edit { return replaceEdit(t, n, "") }

func insertAt(offset uint32, text string) Edit {
	return Edit{Start: offset, End: offset, Replacement: text}
}

// upsertWhitespaceBefore is upsertWhitespaceBeforeMe(text) as an edit.
func upsertWhitespaceBefore(t *Tree, n NodeID, text string) Edit {
	if t.Kind(n) == WHITE_SPACE {
		return replaceEdit(t, n, text)
	}
	if p, ok := t.KtPrevLeaf(n); ok && t.Kind(p) == WHITE_SPACE {
		return replaceEdit(t, p, text)
	}
	return insertAt(t.Start(n), text)
}

// upsertWhitespaceAfter is upsertWhitespaceAfterMe(text) as an edit.
func upsertWhitespaceAfter(t *Tree, n NodeID, text string) Edit {
	if t.Kind(n) == WHITE_SPACE {
		return replaceEdit(t, n, text)
	}
	after, ok := t.NextLeaf(t.LastLeaf(n))
	if ok && t.TextLen(after) == 0 {
		after, ok = t.KtNextLeaf(after)
	}
	if ok && t.Kind(after) == WHITE_SPACE {
		return replaceEdit(t, after, text)
	}
	return insertAt(t.End(n), text)
}

// parentMatching is ASTNode.parent(predicate): the closest strict ancestor matching pred.
func parentMatching(t *Tree, id NodeID, pred func(NodeID) bool) (NodeID, bool) {
	for a, ok := t.ParentOK(id); ok; a, ok = t.ParentOK(a) {
		if pred(a) {
			return a, true
		}
	}
	return 0, false
}

// ktLeavesBackwardsIncludingSelf: id (when a token) then the tokens before it, nearest first.
func ktLeavesBackwardsIncludingSelf(t *Tree, id NodeID, yield func(NodeID) bool) {
	if t.IsLeaf(id) && !yield(id) {
		return
	}
	t.LeavesBefore(id, yield)
}

func isUnicodeWhiteSpace(r rune) bool { return unicode.Is(unicode.White_Space, r) }

// emulatesDetekt1 is detekt1::emulates_1x: the config is read as detekt 1.x with
// detekt-formatting (ktlint 0.50.0) does (the root marker key kestrel-detekt1).
func emulatesDetekt1(cfg *Config) bool {
	for cfg.Parent() != nil {
		cfg = cfg.Parent()
	}
	return cfg.Bool("kestrel-detekt1", false)
}
