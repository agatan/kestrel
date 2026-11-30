package lint

// ktlint's ImportOrdering and NoWildcardImports with ImportPath, PatternEntry and the layout
// parser (rules/internal/importordering; ports of rules/ktlint/import_ordering.rs and
// no_wildcard_imports.rs, see ktlint_rules1.go for the license).

import (
	"errors"
	"sort"
	"strings"

	. "github.com/agatan/ktrs/go/internal/syntax"
)

// importPath is ImportPath as far as needed.
type importPath struct {
	pathStr    string
	isAllUnder bool
	alias      string
	hasAlias   bool
}

// sortKey is import.toString().replace("`", "").
func (p *importPath) sortKey() string {
	s := p.pathStr
	if p.hasAlias {
		s += " as " + p.alias
	}
	return strings.ReplaceAll(s, "`", "")
}

// ktImportPath is KtImportDirective.importPath (false without a reference, like PSI).
func ktImportPath(t *Tree, directive NodeID) (importPath, bool) {
	ref := childOfKinds(t, directive, DOT_QUALIFIED_EXPRESSION, REFERENCE_EXPRESSION)
	if ref == none {
		return importPath{}, false
	}
	// Without backticks and trivia the path is the reference text itself.
	plain := strings.IndexByte(t.Str(ref), '`') < 0
	for d, end := ref+1, t.SubtreeEnd(ref); d < end && plain; d++ {
		plain = !t.Kind(d).IsTrivia()
	}
	p := importPath{pathStr: t.Str(ref)}
	if !plain {
		var b strings.Builder
		for d, end := ref+1, t.SubtreeEnd(ref); d < end; d++ {
			switch k := t.Kind(d); {
			case k == IDENTIFIER:
				b.WriteString(strings.Trim(t.Str(d), "`"))
			case k == DOT:
				b.WriteByte('.')
			case t.IsLeaf(d) && !k.IsTrivia():
				b.WriteString(t.Str(d))
			}
		}
		p.pathStr = b.String()
	}
	if child(t, directive, MUL) != none {
		p.isAllUnder = true
		p.pathStr += ".*"
	}
	if a := child(t, directive, IMPORT_ALIAS); a != none {
		if i := child(t, a, IDENTIFIER); i != none {
			p.alias, p.hasAlias = strings.Trim(t.Str(i), "`"), true
		}
	}
	return p, true
}

// patternEntry is PatternEntry.
type patternEntry struct {
	packageName     string
	withSubpackages bool
	hasAlias        bool
}

func newPatternEntry(pkg string, withSub, hasAlias bool) patternEntry {
	return patternEntry{strings.TrimSuffix(pkg, ".*"), withSub, hasAlias}
}

var (
	blankLineEntry     = newPatternEntry("|", true, false)
	allOtherEntry      = newPatternEntry("*", true, false)
	allOtherAliasEntry = newPatternEntry("^", true, true)
)

func (e patternEntry) matchesPackageName(other string) bool {
	if e == allOtherEntry || e == allOtherAliasEntry {
		return true
	}
	if e == blankLineEntry {
		return false
	}
	if rest, ok := strings.CutPrefix(other, e.packageName); ok {
		return rest == "" || (e.withSubpackages && strings.HasPrefix(rest, "."))
	}
	return false
}

func (e patternEntry) matches(p *importPath) bool {
	return e.matchesPackageName(strings.TrimSuffix(p.pathStr, ".*"))
}

func (e patternEntry) isBetterMatchForPackageThan(entry *patternEntry, p *importPath) bool {
	if e.hasAlias != p.hasAlias || !e.matchesPackageName(p.pathStr) {
		return false
	}
	if entry == nil {
		return true
	}
	if entry.hasAlias != e.hasAlias || e == allOtherEntry {
		return false
	}
	if *entry == allOtherEntry {
		return true
	}
	if entry.withSubpackages != e.withSubpackages {
		return !e.withSubpackages
	}
	return strings.Count(entry.packageName, ".") < strings.Count(e.packageName, ".")
}

// parseImportsLayout is parseImportsLayout (ImportLayoutParser.kt).
func parseImportsLayout(layout string) ([]patternEntry, error) {
	list := strings.Split(layout, ",")
	for i := range list {
		list[i] = strings.TrimSpace(list[i])
	}
	if list[0] == "|" || list[len(list)-1] == "|" {
		return nil, errors.New("Blank lines are not supported in the beginning or end of import list")
	}
	if !contains(list, "*") {
		return nil, errors.New(`<all other imports> symbol ("*") must be present in the custom imports layout`)
	}
	var out []patternEntry
	for _, it := range list {
		if it == "|" {
			out = append(out, blankLineEntry)
			continue
		}
		imp, hasAlias, withSub := it, false, false
		if r, ok := strings.CutPrefix(imp, "^"); ok {
			imp, hasAlias = strings.TrimSpace(r), true
		}
		if strings.HasSuffix(imp, "**") {
			imp, withSub = imp[:len(imp)-1], true
		}
		switch {
		case imp == "*":
			out = append(out, allOtherEntry)
		case imp == "" && hasAlias:
			out = append(out, allOtherAliasEntry)
		default:
			out = append(out, newPatternEntry(imp, withSub, hasAlias))
		}
	}
	return out, nil
}

const (
	ideaLayout         = "*,java.**,javax.**,kotlin.**,^"
	asciiLayout        = "*"
	ideaErrorMessage   = `Imports must be ordered in lexicographic order without any empty lines in-between with "java", "javax", "kotlin" and aliases in the end`
	asciiErrorMessage  = "Imports must be ordered in lexicographic order without any empty lines in-between"
	customErrorMessage = "Imports must be ordered according to the pattern specified in .editorconfig"
)

func mustLayout(l string) []patternEntry {
	p, err := parseImportsLayout(l)
	if err != nil {
		panic(err)
	}
	return p
}

// parseLayoutProperty is the ij_kotlin_imports_layout parser; an invalid value falls back to the
// IDEA layout.
func parseLayoutProperty(v string) []patternEntry {
	switch {
	case strings.TrimSpace(v) == "", v == "idea":
		return mustLayout(ideaLayout)
	case v == "ascii":
		return mustLayout(asciiLayout)
	}
	if p, err := parseImportsLayout(v); err == nil {
		return p
	}
	return mustLayout(ideaLayout)
}

func equalLayouts(a, b []patternEntry) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

type importOrdering struct{ layout []patternEntry }

func (r *importOrdering) errorMessage() string {
	switch {
	case equalLayouts(r.layout, mustLayout(ideaLayout)):
		return ideaErrorMessage
	case equalLayouts(r.layout, mustLayout(asciiLayout)):
		return asciiErrorMessage
	}
	return customErrorMessage
}

// findImportIndex is ImportSorter.findImportIndex.
func (r *importOrdering) findImportIndex(p *importPath) int {
	bestIndex, allOtherAlias, allOther := -1, -1, -1
	var best *patternEntry
	for i := range r.layout {
		e := r.layout[i]
		if e == allOtherAliasEntry {
			allOtherAlias = i
		}
		if e == allOtherEntry {
			allOther = i
		}
		if e.isBetterMatchForPackageThan(best, p) {
			best, bestIndex = &r.layout[i], i
		}
	}
	if bestIndex == -1 && p.hasAlias && allOtherAlias == -1 && allOther != -1 {
		bestIndex = allOther
	}
	return bestIndex
}

func (r *importOrdering) Check(ctx *FileContext) {
	t := ctx.Tree
	for _, list := range ctx.Nodes(IMPORT_LIST) {
		if !t.IsLeaf(list) {
			r.visit(ctx, list)
		}
	}
}

func (r *importOrdering) visit(ctx *FileContext, list NodeID) {
	t := ctx.Tree
	// getUniqueImportsAndBlankLines
	var imports []NodeID
	var seen []string
	duplicates, hasComments, tooMuchWhitespace := false, false, false
	for c := range children(t, list) {
		switch k := t.Kind(c); {
		case k == WHITE_SPACE && strings.Count(t.Str(c), "\n") > 1:
			imports = append(imports, c)
		case k == IMPORT_DIRECTIVE:
			text := t.Str(c)
			if contains(seen, text) {
				duplicates = true
				ctx.emit(list, t.Start(c), "Duplicate '"+text+"' found")
			} else {
				seen = append(seen, text)
				imports = append(imports, c)
			}
		}
		if k := t.Kind(c); k == BLOCK_COMMENT || k == EOL_COMMENT {
			hasComments = true
		}
		if t.IsWhiteSpaceWithoutNewline(c) {
			tooMuchWhitespace = true
		}
	}
	type directive struct {
		node NodeID
		path importPath
	}
	var directives []directive
	for _, i := range imports {
		if t.Kind(i) != IMPORT_DIRECTIVE {
			continue
		}
		if p, ok := ktImportPath(t, i); ok {
			directives = append(directives, directive{i, p})
		}
	}
	sort.SliceStable(directives, func(i, j int) bool {
		a, b := r.findImportIndex(&directives[i].path), r.findImportIndex(&directives[j].path)
		if a != b {
			return a < b
		}
		return directives[i].path.sortKey() < directives[j].path.sortKey()
	})
	// none stands for an inserted blank line ("\n\n").
	var sorted []NodeID
	var prev *importPath
	for i := range directives {
		d := &directives[i]
		index1 := -1
		if prev != nil {
			index1 = r.findImportIndex(prev)
		}
		index2 := r.findImportIndex(&d.path)
		blank := false
		for k := index1 + 1; k < index2; k++ {
			blank = blank || r.layout[k] == blankLineEntry
		}
		if blank && prev != nil {
			sorted = append(sorted, none)
		}
		sorted = append(sorted, d.node)
		prev = &d.path
	}
	msg := r.errorMessage()
	if hasComments {
		ctx.emit(list, t.Start(list), msg+" -- no autocorrection due to comments in the import list")
		return
	}
	tooMuchWhitespace = tooMuchWhitespace && msg != customErrorMessage
	equal := len(imports) == len(sorted)
	for i := 0; equal && i < len(imports); i++ {
		if sorted[i] == none {
			equal = t.Kind(imports[i]) == WHITE_SPACE && t.Str(imports[i]) == "\n\n"
		} else {
			equal = imports[i] == sorted[i]
		}
	}
	fix := func() []Edit {
		var b strings.Builder
		for i, n := range sorted {
			if n == none {
				b.WriteString("\n\n")
				continue
			}
			b.WriteString(t.Str(n))
			if i+1 < len(sorted) && sorted[i+1] != none {
				b.WriteByte('\n')
			}
		}
		return []Edit{replaceEdit(t, list, b.String())}
	}
	if !equal || tooMuchWhitespace {
		ctx.emitFix(list, t.Start(list), msg, fix)
	} else if duplicates && ctx.Autocorrect {
		ctx.findings[len(ctx.findings)-1].Edits = fix()
	}
}

// parseAllowedWildcardImports is parseAllowedWildcardImports (entries are not trimmed, like
// upstream).
func parseAllowedWildcardImports(v string) []patternEntry {
	var out []patternEntry
	for _, imp := range strings.Split(v, ",") {
		if prefix, ok := strings.CutSuffix(imp, "**"); ok {
			out = append(out, newPatternEntry(prefix+"*", true, false))
		} else {
			out = append(out, newPatternEntry(imp, false, false))
		}
	}
	return out
}

func init() {
	register("ImportOrdering", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		def := ideaLayout
		if isAndroid(cfg) {
			def = asciiLayout
		}
		return &importOrdering{layout: parseLayoutProperty(cfg.String("layout", def))}, nil
	})

	register("NoWildcardImports", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		const def = "java.util.*,kotlinx.android.synthetic.**"
		v := cfg.String("packagesToUseImportOnDemandProperty", def)
		var allowed []patternEntry
		switch {
		case v == "unset" && ktCodeStyle(cfg) == styleKtlintOfficial:
		case v == "unset":
			allowed = parseAllowedWildcardImports(def)
		default:
			allowed = parseAllowedWildcardImports(v)
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, n := range ctx.Nodes(IMPORT_DIRECTIVE) {
				p, ok := ktImportPath(t, n)
				if !ok || !p.isAllUnder {
					continue
				}
				ok = false
				for _, e := range allowed {
					ok = ok || e.matches(&p)
				}
				if !ok {
					ctx.emit(n, t.Start(n), "Wildcard import")
				}
			}
		}), nil
	})
}
