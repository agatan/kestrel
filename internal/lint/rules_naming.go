package lint

// The detekt naming rules without type resolution: ports of
// crates/kestrel_lint/src/rules/detekt/naming, themselves ports of detekt-rules-naming (Copyright
// detekt contributors, Apache License 2.0). Modified: translated to Rust, then to Go.

import (
	"fmt"
	"path"
	"strings"

	. "github.com/agatan/kestrel/internal/syntax"
)

// classOrObjectName is KtClassOrObject.name: the identifier, or Companion for an unnamed
// companion object.
func classOrObjectName(t *Tree, id NodeID) (string, bool) {
	if n, ok := name(t, id); ok {
		return n, true
	}
	if t.Kind(id) == OBJECT_DECLARATION && isCompanion(t, id) && !isTopLevel(t, id) {
		return "Companion", true
	}
	return "", false
}

// isContainingExcludedClassOrObject: psiUtil containingClassOrObject?.name matches.
func isContainingExcludedClassOrObject(t *Tree, decl NodeID, pattern *JavaRegex) bool {
	c := containingClassOrObject(t, decl)
	if c == none {
		return false
	}
	n, ok := classOrObjectName(t, c)
	return ok && pattern.Matches(n)
}

// isContainingExcludedClass: containingClass() (closest KtClass, enum entries included, not
// objects) has a matching name.
func isContainingExcludedClass(t *Tree, decl NodeID, pattern *JavaRegex) bool {
	c := strictParentOfKinds(t, decl, CLASS, ENUM_ENTRY)
	if c == none {
		return false
	}
	n, ok := name(t, c)
	return ok && pattern.Matches(n)
}

// ownerFunction is KtParameter.ownerFunction (none for function types, catch clauses, ...).
func ownerFunction(t *Tree, param NodeID) NodeID {
	list := parent(t, param)
	if list == none || t.Kind(list) != VALUE_PARAMETER_LIST {
		return none
	}
	switch o := parent(t, list); t.Kind(o) {
	case FUN, FUNCTION_LITERAL, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, PROPERTY_ACCESSOR:
		return o
	}
	return none
}

// packageQualifiedName is KtPackageDirective.qualifiedName ("" for the root package).
func packageQualifiedName(t *Tree, directive NodeID) string {
	var b strings.Builder
	for r := range descendantsOfKind(t, directive, REFERENCE_EXPRESSION) {
		ident := child(t, r, IDENTIFIER)
		if ident == none {
			continue
		}
		if b.Len() > 0 {
			b.WriteByte('.')
		}
		b.WriteString(unquote(t.Str(ident)))
	}
	return b.String()
}

// visitedWithoutSuper: a rule whose visitClassOrObject does not call super visits class only
// when no class or object encloses it.
func visitedWithoutSuper(t *Tree, class NodeID) bool {
	for a := range ancestors(t, class) {
		if isClassOrObject(t.Kind(a)) {
			return false
		}
	}
	return true
}

func (c *FileContext) reportAtIdent(decl, ident NodeID, message string) {
	c.ReportRange(decl, c.Tree.Start(ident), c.Tree.End(ident), message)
}

// pathGlobToRegex is detekt-psi-utils String.pathGlobToRegex().
func pathGlobToRegex(glob string) string {
	return strings.NewReplacer(".", `\.`, "*", ".*", "?", ".").Replace(glob)
}

// fileNameWithoutSuffix is PsiFile.fileNameWithoutSuffix: strips `.<platform>.kt`, `.kt` or
// `.kts` (first match wins).
func fileNameWithoutSuffix(fileName string, targets []string) string {
	for _, p := range targets {
		if stem, ok := strings.CutSuffix(fileName, ".kt"); ok {
			if stem, ok = strings.CutSuffix(stem, p); ok {
				if stem, ok = strings.CutSuffix(stem, "."); ok {
					return stem
				}
			}
		}
	}
	if s, ok := strings.CutSuffix(fileName, ".kt"); ok {
		return s
	}
	if s, ok := strings.CutSuffix(fileName, ".kts"); ok {
		return s
	}
	return fileName
}

// fileDeclarations is KtFile.declarations (the script's for .kts files).
func fileDeclarations(t *Tree) []NodeID {
	container := RootNode
	if script := child(t, RootNode, SCRIPT); script != none {
		if container = child(t, script, BLOCK); container == none {
			return nil
		}
	}
	var out []NodeID
	for c := range children(t, container) {
		if isDeclaration(t.Kind(c)) {
			out = append(out, c)
		}
	}
	return out
}

// patternRule registers a rule built from regex settings: keys and defaults in pairs.
func regexes(meta *RuleMeta, cfg *Config, keysAndDefaults ...string) ([]*JavaRegex, error) {
	var out []*JavaRegex
	for i := 0; i < len(keysAndDefaults); i += 2 {
		r, err := configRegex(meta, cfg, keysAndDefaults[i], keysAndDefaults[i+1])
		if err != nil {
			return nil, err
		}
		out = append(out, r)
	}
	return out, nil
}

func init() {
	register("ClassNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		pattern, err := configRegex(meta, cfg, "classPattern", "[A-Z][a-zA-Z0-9]*")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, kind := range []Kind{CLASS, OBJECT_DECLARATION} {
				for _, class := range ctx.Nodes(kind) {
					if !visitedWithoutSuper(t, class) {
						continue
					}
					ident := nameIdentifier(t, class)
					if ident == none {
						continue
					}
					if !pattern.Matches(nameOf(t, class)) {
						ctx.reportAtIdent(class, ident, "Class and Object names should match the pattern: "+pattern.String())
					}
				}
			}
		}), nil
	})

	register("ConstructorParameterNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rs, err := regexes(meta, cfg, "parameterPattern", "[a-z][A-Za-z0-9]*", "privateParameterPattern", "[a-z][A-Za-z0-9]*", "excludeClassPattern", "$^")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, parameter := range ctx.Nodes(VALUE_PARAMETER) {
				o := ownerFunction(t, parameter)
				if o == none || (t.Kind(o) != PRIMARY_CONSTRUCTOR && t.Kind(o) != SECONDARY_CONSTRUCTOR) ||
					isContainingExcludedClassOrObject(t, parameter, rs[2]) || isOverride(t, parameter) {
					continue
				}
				n, ok := name(t, parameter)
				if !ok {
					continue
				}
				pattern, message := rs[0], "Constructor parameter names should match the pattern"
				if isPrivate(t, parameter) {
					pattern, message = rs[1], "Constructor private parameter names should match the pattern"
				}
				if !pattern.Matches(n) {
					ctx.Report(parameter, message+": "+pattern.String())
				}
			}
		}), nil
	})

	register("EnumNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		pattern, err := configRegex(meta, cfg, "enumEntryPattern", "[A-Z][_a-zA-Z0-9]*")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			for _, entry := range ctx.Nodes(ENUM_ENTRY) {
				if n, ok := name(ctx.Tree, entry); !ok || !pattern.Matches(n) {
					ctx.reportAtName(entry, "Enum entry names should match the pattern: "+pattern.String())
				}
			}
		}), nil
	})

	register("ForbiddenClassName", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		var forbidden []*JavaRegex
		for _, p := range cfg.StringList("forbiddenName", nil) {
			r, err := NewJavaRegex(pathGlobToRegex(p))
			if err != nil {
				return nil, invalidRegexConfig(meta, "forbiddenName", fmt.Sprintf("invalid pattern %q: %v", p, err), err)
			}
			forbidden = append(forbidden, r)
		}
		return ruleFunc(func(ctx *FileContext) {
			if len(forbidden) == 0 {
				return
			}
			t := ctx.Tree
			for _, kind := range []Kind{CLASS, OBJECT_DECLARATION} {
				for _, class := range ctx.Nodes(kind) {
					if !visitedWithoutSuper(t, class) {
						continue
					}
					n, ok := classOrObjectName(t, class)
					if !ok {
						continue
					}
					var matched []string
					for _, r := range forbidden {
						if r.Matches(n) {
							matched = append(matched, r.String())
						}
					}
					if len(matched) > 0 {
						ctx.reportAtName(class, "Class name "+n+" is forbidden as it matches: "+strings.Join(matched, ", "))
					}
				}
			}
		}), nil
	})

	register("FunctionNameMaxLength", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("maximumFunctionNameLength", 30)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				if isOverride(t, f) || hasModifier(t, f, OPERATOR_KEYWORD) {
					continue
				}
				if n, ok := name(t, f); ok && int64(UTF16Len(n)) > max {
					ctx.reportAtName(f, fmt.Sprintf("Function names should be at most %d characters long.", max))
				}
			}
		}), nil
	})

	register("FunctionNameMinLength", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		min := cfg.Int("minimumFunctionNameLength", 3)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				if isOverride(t, f) || hasModifier(t, f, OPERATOR_KEYWORD) {
					continue
				}
				if n, ok := name(t, f); ok && int64(UTF16Len(n)) < min {
					ctx.reportAtName(f, fmt.Sprintf("Function names should be at least %d characters long.", min))
				}
			}
		}), nil
	})

	register("FunctionNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rs, err := regexes(meta, cfg, "functionPattern", "[a-z][a-zA-Z0-9]*", "excludeClassPattern", "$^")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				if isOverride(t, f) {
					continue
				}
				// nameIdentifier.text: backticks are kept.
				ident := nameIdentifier(t, f)
				if ident == none {
					continue
				}
				fname := t.Str(ident)
				// (typeReference?.typeElement as? KtUserType)?.referencedName
				returnType, hasReturnType := "", false
				if tr := typeReference(t, f); tr != none {
					if te := typeElement(t, tr); te != none && t.Kind(te) == USER_TYPE {
						returnType, hasReturnType = userTypeReferencedName(t, te)
					}
				}
				if !isContainingExcludedClassOrObject(t, f, rs[1]) && !rs[0].Matches(fname) && !(hasReturnType && fname == returnType) {
					ctx.reportAtIdent(f, ident, "Function names should match the pattern: "+rs[0].String())
				}
			}
		}), nil
	})

	register("FunctionParameterNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rs, err := regexes(meta, cfg, "parameterPattern", "[a-z][A-Za-z0-9]*", "excludeClassPattern", "$^")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, parameter := range ctx.Nodes(VALUE_PARAMETER) {
				n, ok := name(t, parameter)
				if !ok {
					continue
				}
				f := ownerFunction(t, parameter)
				if f == none || t.Kind(f) != FUN || isContainingExcludedClass(t, parameter, rs[1]) || isOverride(t, f) {
					continue
				}
				if !rs[0].Matches(n) {
					ctx.Report(parameter, "Function parameter names should match the pattern: "+rs[0].String())
				}
			}
		}), nil
	})

	register("InvalidPackageDeclaration", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		var root []string
		if r := cfg.String("rootPackage", ""); r != "" {
			root = strings.Split(r, ".")
		}
		requireRoot := cfg.Bool("requireRootInDeclaration", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			directive := child(t, RootNode, PACKAGE_DIRECTIVE)
			if directive == none {
				return
			}
			qn := packageQualifiedName(t, directive)
			if qn == "" {
				return
			}
			pkg := strings.Split(qn, ".")
			// FqName.startsWith: segment-wise prefix.
			startsWithRoot := len(pkg) >= len(root)
			for i := 0; startsWithRoot && i < len(root); i++ {
				startsWithRoot = pkg[i] == root[i]
			}
			if requireRoot && !startsWithRoot {
				ctx.Report(directive, "The package declaration is missing the root package")
				return
			}
			drop := 0
			if startsWithRoot {
				drop = len(root)
			}
			expected := strings.Join(pkg[drop:], "|")
			if expected == "" {
				return
			}
			// The name elements of Path(file).parent joined with `|` end with `|` + expected.
			var parts []string
			for _, c := range strings.Split(path.Dir(ctx.Path), "/") {
				if c != "" && c != "." && c != ".." {
					parts = append(parts, c)
				}
			}
			if !strings.HasSuffix(strings.Join(parts, "|"), "|"+expected) {
				ctx.Report(directive, "The package declaration does not match the actual file location.")
			}
		}), nil
	})

	register("LambdaParameterNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		pattern, err := configRegex(meta, cfg, "parameterPattern", "[a-z][A-Za-z0-9]*|_")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			check := func(declaration NodeID) {
				ident := nameIdentifier(t, declaration)
				// nameIdentifier.text: backticks are kept.
				if ident != none && !pattern.Matches(t.Str(ident)) {
					ctx.reportAtIdent(declaration, ident, "Lambda parameter names should match the pattern: "+pattern.String())
				}
			}
			for _, lambda := range ctx.Nodes(LAMBDA_EXPRESSION) {
				for _, param := range valueParameters(t, lambda) {
					if d := child(t, param, DESTRUCTURING_DECLARATION); d != none {
						for _, entry := range childrenOfKind(t, d, DESTRUCTURING_DECLARATION_ENTRY) {
							check(entry)
						}
					} else {
						check(param)
					}
				}
			}
		}), nil
	})

	register("MatchingDeclarationName", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		mustBeFirst := cfg.Bool("mustBeFirst", true)
		targets := cfg.StringList("multiplatformTargets", []string{"ios", "android", "js", "jvm", "native", "iosArm64", "iosX64", "macosX64", "mingwX64", "linuxX64"})
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			all := fileDeclarations(t)
			declaration, count := none, 0
			for _, d := range all {
				if (t.Kind(d) == CLASS || t.Kind(d) == OBJECT_DECLARATION) && !isPrivate(t, d) {
					if count == 0 {
						declaration = d
					}
					count++
				}
			}
			if count != 1 || (mustBeFirst && all[0] != declaration) {
				return
			}
			filename := fileNameWithoutSuffix(path.Base(ctx.Path), targets)
			declName, hasName := name(t, declaration)
			for _, d := range all {
				if t.Kind(d) == TYPEALIAS {
					if n, ok := name(t, d); ok && n == filename {
						return
					}
				}
			}
			if hasName && declName == filename {
				return
			}
			if !hasName {
				declName = "null"
			}
			ident := nameOrSelf(t, declaration)
			// detekt attaches the finding to the file: only @file:Suppress suppresses it.
			ctx.ReportRange(RootNode, t.Start(ident), t.End(ident),
				"The file name '"+filename+"' does not match the name of the single top-level declaration '"+declName+"'.")
		}), nil
	})

	register("ObjectPropertyNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rs, err := regexes(meta, cfg, "constantPattern", "[A-Za-z][_A-Za-z0-9]*", "propertyPattern", "[A-Za-z][_A-Za-z0-9]*",
			"privatePropertyPattern", "(_)?[A-Za-z][_A-Za-z0-9]*")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, property := range ctx.Nodes(PROPERTY) {
				// isMember && the enclosing KtClassOrObject is an object declaration.
				if !isMember(t, property) {
					continue
				}
				if c := strictParentOfKinds(t, property, CLASS, OBJECT_DECLARATION, ENUM_ENTRY); c == none || t.Kind(c) != OBJECT_DECLARATION {
					continue
				}
				pattern, message := rs[1], "Object property names should match the pattern"
				if hasModifier(t, property, CONST_KEYWORD) {
					pattern, message = rs[0], "Object constant names should match the pattern"
				} else if isPrivate(t, property) {
					pattern, message = rs[2], "Private object property names should match the pattern"
				}
				if n, ok := name(t, property); !ok || !pattern.Matches(n) {
					ctx.reportAtName(property, message+": "+pattern.String())
				}
			}
		}), nil
	})

	register("PackageNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		pattern, err := configRegex(meta, cfg, "packagePattern", `[a-z]+(\.[a-z][A-Za-z0-9]*)*`)
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			directive := child(ctx.Tree, RootNode, PACKAGE_DIRECTIVE)
			if directive == none {
				return
			}
			if n := packageQualifiedName(ctx.Tree, directive); n != "" && !pattern.Matches(n) {
				ctx.Report(directive, "Package name should match the pattern: "+pattern.String())
			}
		}), nil
	})

	register("TopLevelPropertyNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rs, err := regexes(meta, cfg, "constantPattern", "[A-Z][_A-Z0-9]*", "propertyPattern", "[A-Za-z][_A-Za-z0-9]*",
			"privatePropertyPattern", "_?[A-Za-z][_A-Za-z0-9]*")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, property := range ctx.Nodes(PROPERTY) {
				// isExtensionDeclaration(): properties with a receiver type are skipped.
				if !isTopLevel(t, property) || receiverTypeReference(t, property) != none {
					continue
				}
				pattern, message := rs[1], "Top level property names should match the pattern"
				if hasModifier(t, property, CONST_KEYWORD) {
					pattern, message = rs[0], "Top level constant names should match the pattern"
				} else if isPrivate(t, property) {
					pattern, message = rs[2], "Private top level property names should match the pattern"
				}
				if n, ok := name(t, property); !ok || !pattern.Matches(n) {
					ctx.reportAtName(property, message+": "+pattern.String())
				}
			}
		}), nil
	})

	register("VariableMaxLength", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		max := cfg.Int("maximumVariableNameLength", 64)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, p := range ctx.Nodes(PROPERTY) {
				if isOverride(t, p) {
					continue
				}
				if n, ok := name(t, p); ok && int64(UTF16Len(n)) > max {
					ctx.reportAtName(p, fmt.Sprintf("Variable names should be at most %d characters long.", max))
				}
			}
		}), nil
	})

	register("VariableMinLength", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		min := cfg.Int("minimumVariableNameLength", 1)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, p := range ctx.Nodes(PROPERTY) {
				// isSingleUnderscore(): nameIdentifier.text == "_" (a backticked `_` is checked).
				if isOverride(t, p) || nameText(t, p) == "_" {
					continue
				}
				if n, ok := name(t, p); ok && int64(UTF16Len(n)) < min {
					ctx.reportAtName(p, fmt.Sprintf("Variable names should be at least %d characters long.", min))
				}
			}
		}), nil
	})

	register("VariableNaming", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		rs, err := regexes(meta, cfg, "variablePattern", "[a-z][A-Za-z0-9]*", "privateVariablePattern", "(_)?[a-z][A-Za-z0-9]*", "excludeClassPattern", "$^")
		if err != nil {
			return nil, err
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, p := range ctx.Nodes(PROPERTY) {
				n, ok := name(t, p)
				// isPropertyTopLevelOrInCompanion(): top level, or inside any object.
				if !ok || isTopLevel(t, p) || strictParentOfKinds(t, p, OBJECT_DECLARATION) != none {
					continue
				}
				if nameText(t, p) == "_" || isContainingExcludedClassOrObject(t, p, rs[2]) || isOverride(t, p) {
					continue
				}
				pattern, message := rs[0], "Variable names should match the pattern"
				if isPrivate(t, p) {
					pattern, message = rs[1], "Private variable names should match the pattern"
				}
				if !pattern.Matches(n) {
					ctx.reportAtName(p, message+": "+pattern.String())
				}
			}
		}), nil
	})
}

// nameText is the text of the name identifier with backticks ("\x00": none).
func nameText(t *Tree, id NodeID) string {
	if i := nameIdentifier(t, id); i != none {
		return t.Str(i)
	}
	return "\x00"
}
