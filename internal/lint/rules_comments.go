package lint

// The detekt comments rules: ports of crates/kestrel_lint/src/rules/detekt/comments, themselves
// ports of detekt-rules-comments (Copyright detekt contributors, Apache License 2.0). Modified:
// translated to Rust, then to Go.

import (
	"fmt"
	"strings"
	"unicode"

	. "github.com/agatan/kestrel/internal/syntax"
)

// psiIsPublic is psiUtil KtModifierListOwner.isPublic: not local, and no visibility modifier
// or `public`.
func psiIsPublic(t *Tree, id NodeID) bool {
	if isDeclarationLocal(t, id) {
		return false
	}
	if ml := modifierList(t, id); ml != none {
		if v := childOfKinds(t, ml, PUBLIC_KEYWORD, PRIVATE_KEYWORD, PROTECTED_KEYWORD, INTERNAL_KEYWORD); v != none {
			return t.Kind(v) == PUBLIC_KEYWORD
		}
	}
	return true
}

func psiIsPublicNotOverridden(t *Tree, id NodeID, considerProtected bool) bool {
	return (psiIsPublic(t, id) || (considerProtected && isProtected(t, id))) && !isOverride(t, id)
}

// isPublicInherited is detekt's KtNamedDeclaration.isPublicInherited: every containing class or
// object is public (or protected, if so configured).
func isPublicInherited(t *Tree, id NodeID, considerProtected bool) bool {
	for c := containingClassOrObject(t, id); c != none; c = containingClassOrObject(t, c) {
		if !psiIsPublic(t, c) && !(considerProtected && isProtected(t, c)) {
			return false
		}
	}
	return true
}

// commentsNameAsSafeName is KtNamedDeclaration.nameAsSafeName.asString() (constructors use
// their class's name, an unnamed companion is Companion).
func commentsNameAsSafeName(t *Tree, id NodeID) string {
	n, ok := "", false
	switch t.Kind(id) {
	case SECONDARY_CONSTRUCTOR, PRIMARY_CONSTRUCTOR:
		if c := containingClassOrObject(t, id); c != none {
			n, ok = name(t, c)
		}
	case OBJECT_DECLARATION:
		if nameIdentifier(t, id) == none && isCompanion(t, id) {
			n, ok = "Companion", true
		} else {
			n, ok = name(t, id)
		}
	default:
		n, ok = name(t, id)
	}
	if !ok {
		return "<no name provided>"
	}
	return n
}

// commentsReportAtName is Entity.atName(declaration): constructors have no name identifier.
func (c *FileContext) commentsReportAtName(decl NodeID, message string) {
	ident := none
	if k := c.Tree.Kind(decl); k != SECONDARY_CONSTRUCTOR && k != PRIMARY_CONSTRUCTOR {
		ident = nameIdentifier(c.Tree, decl)
	}
	if ident == none {
		ident = decl
	}
	c.ReportRange(decl, c.Tree.Start(ident), c.Tree.End(ident), message)
}

func isScriptLevel(t *Tree, id NodeID) bool {
	p := parent(t, id)
	if p == none || t.Kind(p) != BLOCK {
		return false
	}
	s := parent(t, p)
	return s != none && t.Kind(s) == SCRIPT
}

// isLocalProperty is KtProperty.isLocal().
func isLocalProperty(t *Tree, property NodeID) bool {
	p, ok := t.ParentOK(property)
	return !(ok && (t.Kind(p) == KT_FILE || t.Kind(p) == CLASS_BODY)) && !isScriptLevel(t, property)
}

func isLocalFunction(t *Tree, function NodeID) bool {
	p, ok := t.ParentOK(function)
	return !(!ok || t.Kind(p) == KT_FILE || t.Kind(p) == CLASS_BODY) && !isScriptLevel(t, function)
}

func isFunctionKind(k Kind) bool {
	return k == FUN || k == FUNCTION_LITERAL || k == PRIMARY_CONSTRUCTOR || k == SECONDARY_CONSTRUCTOR
}

// isMemberOfObjectExpression is KtPsiUtil.isMemberOfObjectExpression.
func isMemberOfObjectExpression(t *Tree, decl NodeID) bool {
	body := parent(t, decl)
	if body == none || t.Kind(body) != CLASS_BODY {
		return false
	}
	object := parent(t, body)
	if object == none || t.Kind(object) != OBJECT_DECLARATION {
		return false
	}
	l := parent(t, object)
	return l != none && t.Kind(l) == OBJECT_LITERAL
}

// isDeclarationLocal is KtPsiUtil.isLocal(declaration).
func isDeclarationLocal(t *Tree, decl NodeID) bool {
	switch t.Kind(decl) {
	case TYPE_PARAMETER:
		owner := none
		for a := range ancestors(t, decl) {
			if isNamedDeclaration(t.Kind(a)) {
				owner = a
				break
			}
		}
		if owner == none {
			return false
		}
		decl = owner
	case VALUE_PARAMETER:
		for a := range ancestors(t, decl) {
			if t.Kind(a) == FUNCTION_TYPE {
				return true
			}
		}
		p := parent(t, decl)
		owner := none
		if p != none {
			owner = parent(t, p)
		}
		if hasValOrVar(t, decl) && owner != none && t.Kind(owner) == PRIMARY_CONSTRUCTOR {
			if class := parent(t, owner); class != none {
				return isDeclarationLocal(t, class)
			}
			return false
		}
		if p != none && t.Kind(p) != FOR && owner != none && t.Kind(owner) == FUN {
			decl = owner
		}
	}
	nonLocalCallable := false
	switch t.Kind(decl) {
	case PROPERTY:
		nonLocalCallable = !isLocalProperty(t, decl)
	case FUN:
		nonLocalCallable = !isLocalFunction(t, decl)
	}
	// Parents are read with ParentOK: the file (the root) is a parent like any other here.
	for cur, hasCur := t.ParentOK(decl); hasCur; {
		kind := t.Kind(cur)
		if kind == KT_FILE {
			return false
		}
		p, hasP := t.ParentOK(cur)
		pk := Kind(0)
		if hasP {
			pk = t.Kind(p)
		}
		if hasP && pk == SCRIPT {
			return false
		}
		if kind == CLASS_INITIALIZER {
			return true
		}
		if kind == PROPERTY || isFunctionKind(kind) {
			switch {
			case hasP && pk == KT_FILE:
				return true
			case hasP && pk == CLASS_BODY && !isMemberOfObjectExpression(t, cur):
				return true
			case hasP && pk == BLOCK:
				if g := parent(t, p); g != none && t.Kind(g) == SCRIPT {
					return true
				}
			}
		}
		if kind == VALUE_PARAMETER {
			return true
		}
		if kind == VALUE_ARGUMENT && !nonLocalCallable {
			return true
		}
		if kind == BLOCK && (!nonLocalCallable || !hasP || pk != FUNCTION_LITERAL) {
			return true
		}
		if kind == DELEGATED_SUPER_TYPE_ENTRY || kind == SUPER_TYPE_CALL_ENTRY {
			if p != none {
				if g := parent(t, p); g != none && isClassOrObject(t.Kind(g)) {
					if gp := parent(t, g); gp == none || t.Kind(gp) != OBJECT_LITERAL {
						return true
					}
				}
			}
		}
		// An enum entry body is an anonymous object, so its members are local.
		if kind == CLASS_BODY && hasP && pk == ENUM_ENTRY {
			return true
		}
		cur, hasCur = p, hasP
	}
	return false
}

func init() {
	register("AbsentOrWrongFileLicense", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		template := cfg.String("licenseTemplate", "")
		var re *JavaRegex
		if cfg.Bool("licenseTemplateIsRegex", false) {
			// licenseTemplate.toRegex(RegexOption.MULTILINE)
			r, err := NewJavaRegex("(?m)" + template)
			if err != nil {
				return nil, invalidRegexConfig(meta, "licenseTemplate", "invalid regex: "+err.Error(), err)
			}
			re = r
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			text := t.Str(RootNode)
			if re != nil {
				if s, _, ok := re.Find(text); ok && s == 0 {
					return
				}
			} else if strings.HasPrefix(text, template) {
				return
			}
			element := atPackageOrFirstDecl(t)
			fileName := ctx.Path[strings.LastIndexAny(ctx.Path, `/\`)+1:]
			ctx.Report(element, "Expected license not found or incorrect in the file: "+fileName+".")
		}), nil
	})

	simple("DeprecatedBlockTag", func(ctx *FileContext) {
		t := ctx.Tree
		for _, doc := range ctx.Nodes(DOC_COMMENT) {
			if !strings.Contains(t.Str(doc), "@deprecated") {
				continue
			}
			decl := docOwner(t, doc)
			if decl == none {
				continue
			}
			for _, s := range ctx.kdoc(doc).Sections() {
				for range s.FindTagsByName("deprecated") {
					ctx.Report(decl, "@deprecated tag block does not properly report deprecation in Kotlin, use @Deprecated annotation instead")
				}
			}
		}
	})

	simple("DocumentationOverPrivateFunction", func(ctx *FileContext) {
		t := ctx.Tree
		for _, f := range ctx.Nodes(FUN) {
			if strictParentOfKinds(t, f, FUN) != none {
				continue
			}
			if docComment(t, f) != none && isPrivate(t, f) {
				ctx.commentsReportAtName(f, "The function "+commentsNameAsSafeName(t, f)+" has a comment. Prefer renaming the function giving it a more self-explanatory name.")
			}
		}
	})

	simple("DocumentationOverPrivateProperty", func(ctx *FileContext) {
		t := ctx.Tree
		for _, p := range ctx.Nodes(PROPERTY) {
			if strictParentOfKinds(t, p, PROPERTY) != none {
				continue
			}
			if docComment(t, p) != none && isPrivate(t, p) {
				ctx.commentsReportAtName(p, "Private properties should be named in a self-explanatory manner without the need for a  comment.")
			}
		}
	})

	register("EndOfSentenceFormat", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		format, err := configRegex(meta, cfg, "endOfSentenceFormat", `([.?!][ \t\n\r\f<])|([.?!:]$)`)
		if err != nil {
			return nil, err
		}
		// Regex.containsMatchIn; Java's `$` also matches before a final line terminator.
		containsMatch := func(text string) bool {
			if format.ContainsMatchIn(text) {
				return true
			}
			for _, suffix := range []string{"\r\n", "\n", "\r", "\u0085", " ", " "} {
				if s, ok := strings.CutSuffix(text, suffix); ok {
					return format.ContainsMatchIn(s)
				}
			}
			return false
		}
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, doc := range ctx.Nodes(DOC_COMMENT) {
				if docOwner(t, doc) == none {
					continue
				}
				section := ctx.kdoc(doc).DefaultSection()
				text := section.Content()
				if text == "" || startsWithHTMLTag(text) {
					continue
				}
				if !containsMatch(text) && !lastArgumentMatchesURL(text) {
					start, end := section.Range()
					// The section's nearest KtElement is the KDoc's parent.
					element := parent(t, doc)
					if element == none {
						element = doc
					}
					ctx.ReportRange(element, start, end, "The first sentence of this KDoc does not end with the correct punctuation.")
				}
			}
		}), nil
	})

	simple("KDocReferencesNonPublicProperty", func(ctx *FileContext) {
		t := ctx.Tree
		// detekt registers every named declaration with its topmost enclosing KtClass.
		for _, class := range ctx.Nodes(CLASS) {
			if strictParentOfKinds(t, class, CLASS, ENUM_ENTRY) != none {
				continue
			}
			d := docComment(t, class)
			if d == none {
				continue
			}
			comment := t.Str(d)
			publicNames := map[string]bool{}
			var private []NodeID
			for id, end := class+1, t.SubtreeEnd(class); id < end; id++ {
				switch t.Kind(id) {
				case CLASS, OBJECT_DECLARATION, FUN, PROPERTY, TYPEALIAS, ENUM_ENTRY, VALUE_PARAMETER, TYPE_PARAMETER, DESTRUCTURING_DECLARATION_ENTRY:
				default:
					continue
				}
				if isNonPublicInherited(t, id) {
					if t.Kind(id) == PROPERTY {
						private = append(private, id)
					}
				} else {
					publicNames[objectQualifiedName(t, id)] = true
				}
			}
			for _, p := range private {
				q := objectQualifiedName(t, p)
				if !publicNames[q] && strings.Contains(comment, "["+q+"]") && !strings.Contains(comment, "["+q+"][") {
					ctx.commentsReportAtName(p, "The property "+commentsNameAsSafeName(t, p)+" is non-public and should not be referenced from KDoc comments.")
				}
			}
		}
	})

	register("OutdatedDocumentation", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &outdatedDocumentation{
			matchTypeParameters:               cfg.Bool("matchTypeParameters", true),
			matchDeclarationsOrder:            cfg.Bool("matchDeclarationsOrder", true),
			allowParamOnConstructorProperties: cfg.Bool("allowParamOnConstructorProperties", false),
			exhaustive:                        cfg.Bool("exhaustive", true),
		}
		return r, nil
	})

	register("UndocumentedPublicClass", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		r := &undocumentedPublicClass{
			nested:                 cfg.Bool("searchInNestedClass", true),
			inner:                  cfg.Bool("searchInInnerClass", true),
			innerObject:            cfg.Bool("searchInInnerObject", true),
			innerInterface:         cfg.Bool("searchInInnerInterface", true),
			protected:              cfg.Bool("searchInProtectedClass", false),
			ignoreDefaultCompanion: cfg.Bool("ignoreDefaultCompanionObject", false),
		}
		return r, nil
	})

	register("UndocumentedPublicFunction", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		protected := cfg.Bool("searchProtectedFunction", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			for _, f := range ctx.Nodes(FUN) {
				if strictParentOfKinds(t, f, FUN) != none || docComment(t, f) != none {
					continue
				}
				classesPublic := true
				for a := range ancestors(t, f) {
					if isClassOrObject(t.Kind(a)) && !psiIsPublic(t, a) && !(protected && isProtected(t, a)) {
						classesPublic = false
						break
					}
				}
				if classesPublic && psiIsPublicNotOverridden(t, f, protected) {
					ctx.commentsReportAtName(f, "The function "+commentsNameAsSafeName(t, f)+" is missing documentation.")
				}
			}
		}), nil
	})

	register("UndocumentedPublicProperty", func(meta *RuleMeta, cfg *Config) (Rule, error) {
		protected := cfg.Bool("searchProtectedProperty", false)
		ignoreEnumEntries := cfg.Bool("ignoreEnumEntries", false)
		return ruleFunc(func(ctx *FileContext) {
			t := ctx.Tree
			classComment := func(decl NodeID) (string, bool) {
				if c := containingClassOrObject(t, decl); c != none {
					if d := docComment(t, c); d != none {
						return t.Str(d), true
					}
				}
				return "", false
			}
			undocumented := func(decl NodeID, comment string, has bool) bool {
				if !has {
					return true
				}
				n := commentsNameAsSafeName(t, decl)
				return !strings.Contains(comment, "["+n+"]") && !strings.Contains(comment, "@property "+n) && !strings.Contains(comment, "@param "+n)
			}
			report := func(decl NodeID) {
				ctx.commentsReportAtName(decl, "The property "+commentsNameAsSafeName(t, decl)+" is missing documentation.")
			}
			for _, ctor := range ctx.Nodes(PRIMARY_CONSTRUCTOR) {
				if !isPublicInherited(t, ctor, false) {
					continue
				}
				comment, has := classComment(ctor)
				for _, p := range valueParameters(t, ctor) {
					if psiIsPublicNotOverridden(t, p, false) && hasValOrVar(t, p) && undocumented(p, comment, has) && docComment(t, p) == none {
						report(p)
					}
				}
			}
			for _, p := range ctx.Nodes(PROPERTY) {
				if !isPublicInherited(t, p, protected) || isLocalProperty(t, p) || docComment(t, p) != none {
					continue
				}
				c := containingClassOrObject(t, p)
				inPublic := isTopLevel(t, p) || (c != none && psiIsPublic(t, c))
				comment, has := classComment(p)
				if inPublic && psiIsPublicNotOverridden(t, p, protected) && undocumented(p, comment, has) {
					report(p)
				}
			}
			if !ignoreEnumEntries {
				for _, e := range ctx.Nodes(ENUM_ENTRY) {
					if isPublicInherited(t, e, protected) && docComment(t, e) == none {
						report(e)
					}
				}
			}
		}), nil
	})
}

// isNonPublicInherited: not public/protected, or inside a non-public object (chain of objects).
func isNonPublicInherited(t *Tree, decl NodeID) bool {
	if !psiIsPublic(t, decl) && !isProtected(t, decl) {
		return true
	}
	for c := containingClassOrObject(t, decl); c != none && t.Kind(c) == OBJECT_DECLARATION; c = containingClassOrObject(t, c) {
		if !psiIsPublic(t, c) {
			return true
		}
	}
	return false
}

// objectQualifiedName is qualifiedName(): the name prefixed by the enclosing objects' names.
func objectQualifiedName(t *Tree, decl NodeID) string {
	n := commentsNameAsSafeName(t, decl)
	for c := containingClassOrObject(t, decl); c != none && t.Kind(c) == OBJECT_DECLARATION; c = containingClassOrObject(t, c) {
		n = commentsNameAsSafeName(t, c) + "." + n
	}
	return n
}

// startsWithHTMLTag is startsWith("<") && contains(Regex("^<.+>")).
func startsWithHTMLTag(text string) bool {
	rest, ok := strings.CutPrefix(text, "<")
	if !ok {
		return false
	}
	if i := strings.IndexAny(rest, "\n\r\u0085  "); i >= 0 {
		rest = rest[:i]
	}
	for i, r := range []rune(rest) {
		if i >= 1 && r == '>' {
			return true
		}
	}
	return false
}

// lastArgumentMatchesURL is detekt's String.lastArgumentMatchesUrl().
func lastArgumentMatchesURL(text string) bool {
	trimmed := strings.TrimRightFunc(text, ktIsWhitespace)
	last := trimmed[strings.LastIndexAny(trimmed, " \t\n\x0b\x0c\r")+1:]
	return isValidURL(last)
}

// isValidURL approximates java.net.URL(spec).toURI() succeeding.
func isValidURL(spec string) bool {
	spec = strings.TrimFunc(spec, func(r rune) bool { return r <= ' ' })
	colon := strings.IndexByte(spec, ':')
	if colon < 0 {
		return false
	}
	scheme := spec[:colon]
	if scheme == "" || !isASCIILetter(scheme[0]) {
		return false
	}
	for i := 0; i < len(scheme); i++ {
		c := scheme[i]
		if !(isASCIILetter(c) || ('0' <= c && c <= '9') || c == '+' || c == '-' || c == '.') {
			return false
		}
	}
	switch strings.ToLower(scheme) {
	case "http", "https", "ftp", "file", "jar", "mailto", "jrt":
	default:
		return false
	}
	rest := spec[colon+1:]
	if rest == "" || (strings.ToLower(scheme) == "jar" && !strings.Contains(rest, "!/")) {
		return false
	}
	body, fragment, hasFragment := strings.Cut(rest, "#")
	if body == "" || (hasFragment && strings.Contains(fragment, "#")) {
		return false
	}
	p := body
	if after, ok := strings.CutPrefix(body, "//"); ok {
		end := strings.IndexAny(after, "/?")
		if end < 0 {
			end = len(after)
		}
		authority := after[:end]
		p = after[end:]
		hostPort := authority
		if i := strings.LastIndexByte(authority, '@'); i >= 0 {
			hostPort = authority[i+1:]
		}
		port, hasPort := "", false
		if close := strings.LastIndexByte(hostPort, ']'); close >= 0 {
			port, hasPort = strings.CutPrefix(hostPort[close+1:], ":")
		} else {
			_, port, hasPort = strings.Cut(hostPort, ":")
		}
		if hasPort {
			for i := 0; i < len(port); i++ {
				if port[i] < '0' || port[i] > '9' {
					return false
				}
			}
		}
		if !uriCharsOK(authority, true) {
			return false
		}
	}
	return uriCharsOK(p, false) && (!hasFragment || uriCharsOK(fragment, false))
}

func isASCIILetter(c byte) bool { return ('a' <= c && c <= 'z') || ('A' <= c && c <= 'Z') }

func isHex(c byte) bool {
	return ('0' <= c && c <= '9') || ('a' <= c && c <= 'f') || ('A' <= c && c <= 'F')
}

// uriCharsOK: the characters java.net.URI accepts.
func uriCharsOK(s string, authority bool) bool {
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case c == '%':
			if !(i+2 < len(s) && isHex(s[i+1]) && isHex(s[i+2])) {
				return false
			}
			i += 2
		case c == '[' || c == ']':
			if !authority {
				return false
			}
		case isASCIILetter(c) || ('0' <= c && c <= '9'):
		case strings.IndexByte("-_.!~*'();/?:@&=+$,", c) >= 0:
		case c < 0x80:
			return false
		}
	}
	for _, r := range s {
		if r >= 0x80 && (unicode.IsControl(r) || unicode.Is(unicode.White_Space, r)) {
			return false
		}
	}
	return true
}

type undocumentedPublicClass struct {
	nested, inner, innerObject, innerInterface, protected, ignoreDefaultCompanion bool
}

// skipsObject: visitObjectDeclaration returns without visiting the object's members.
func (r *undocumentedPublicClass) skipsObject(t *Tree, object NodeID) bool {
	defaultCompanion := isCompanion(t, object) && commentsNameAsSafeName(t, object) == "Companion" && nameText(t, object) != "Companion"
	return (defaultCompanion && (!psiIsPublic(t, object) || r.ignoreDefaultCompanion)) || isDeclarationLocal(t, object) || !r.innerObject
}

func (r *undocumentedPublicClass) Check(ctx *FileContext) {
	t := ctx.Tree
	visited := func(id NodeID) bool {
		for a := range ancestors(t, id) {
			if t.Kind(a) == OBJECT_DECLARATION && r.skipsObject(t, a) {
				return false
			}
		}
		return true
	}
	report := func(e NodeID) {
		if isPublicInherited(t, e, r.protected) && psiIsPublicNotOverridden(t, e, r.protected) && docComment(t, e) == none {
			ctx.commentsReportAtName(e, commentsNameAsSafeName(t, e)+" is missing required documentation.")
		}
	}
	for _, class := range ctx.Nodes(CLASS) {
		top, iface, inner := isTopLevel(t, class), isInterface(t, class), isInner(t, class)
		requires := top || (!iface && inner && r.inner) || (!iface && !top && !inner && r.nested) || (!top && iface && r.innerInterface)
		if requires && visited(class) {
			report(class)
		}
	}
	for _, object := range ctx.Nodes(OBJECT_DECLARATION) {
		if !r.skipsObject(t, object) && visited(object) {
			report(object)
		}
	}
}

type docDeclType uint8

const (
	declParam docDeclType = iota
	declProperty
	declAny
)

type docDecl struct {
	name string
	ty   docDeclType
}

type outdatedDocumentation struct {
	matchTypeParameters, matchDeclarationsOrder, allowParamOnConstructorProperties, exhaustive bool
}

func (r *outdatedDocumentation) Check(ctx *FileContext) {
	t := ctx.Tree
	report := func(element NodeID, reason string) {
		ctx.commentsReportAtName(element, "Documentation of "+commentsNameAsSafeName(t, element)+" is outdated: "+reason)
	}
	// visitClass (also called for enum entries).
	for _, kind := range []Kind{CLASS, ENUM_ENTRY} {
		for _, class := range ctx.Nodes(kind) {
			doc, ok := docDeclarations(t, class)
			if !ok {
				continue
			}
			decls := r.classDeclarations(t, class)
			reason, mismatch := r.mismatchReason(doc, decls)
			if !mismatch {
				continue
			}
			pc := primaryConstructor(t, class)
			internalOrPrivate := pc != none && (isInternal(t, pc) || isPrivate(t, pc))
			ok = !internalOrPrivate
			if !ok {
				var withoutParams []docDecl
				for _, d := range decls {
					if d.ty != declParam {
						withoutParams = append(withoutParams, d)
					}
				}
				_, ok = r.mismatchReason(doc, withoutParams)
			}
			if ok {
				report(class, reason)
			}
		}
	}
	for _, ctor := range ctx.Nodes(SECONDARY_CONSTRUCTOR) {
		doc, ok := docDeclarations(t, ctor)
		if !ok {
			continue
		}
		if reason, mismatch := r.mismatchReason(doc, r.valueParameterDeclarations(t, valueParameters(t, ctor))); mismatch {
			report(ctor, reason)
		}
	}
	for _, f := range ctx.Nodes(FUN) {
		doc, ok := docDeclarations(t, f)
		if !ok {
			continue
		}
		decls := r.typeParameterDeclarations(t, f)
		for _, p := range valueParameters(t, f) {
			if n, ok := name(t, p); ok {
				decls = append(decls, docDecl{n, declParam})
			}
		}
		if reason, mismatch := r.mismatchReason(doc, decls); mismatch {
			report(f, reason)
		}
	}
}

// docDeclarations are the @param / @property declarations of element's KDoc (false without
// KDoc or when it documents no parameters).
func docDeclarations(t *Tree, element NodeID) ([]docDecl, bool) {
	doc := docComment(t, element)
	if doc == none {
		return nil, false
	}
	text := t.Str(doc)
	if !strings.Contains(text, "@param") && !strings.Contains(text, "@property") && !strings.Contains(strings.ToLower(text), "@p") {
		return nil, false
	}
	var out []docDecl
	for _, s := range kdocOf(t, doc).Sections() {
		for _, tag := range s.Tags() {
			if subject, ok := tag.SubjectName(); ok {
				switch tag.KnownTag() {
				case TagParam:
					out = append(out, docDecl{subject, declParam})
				case TagProperty:
					out = append(out, docDecl{subject, declProperty})
				}
			}
			out = findSwallowedDeclarations(tag.Text(), out)
		}
	}
	return out, len(out) > 0
}

// findSwallowedDeclarations recovers the tags the KDoc lexer merged into a tag whose
// description is only an inline code span (it continues on the following lines).
func findSwallowedDeclarations(text string, out []docDecl) []docDecl {
	inFence := false
	for i, line := range ktLines(text) {
		if i == 0 {
			continue
		}
		line = strings.TrimLeftFunc(line, ktIsWhitespace)
		line = strings.TrimFunc(strings.TrimPrefix(line, "*"), ktIsWhitespace)
		if strings.HasPrefix(line, "```") {
			inFence = !inFence
			continue
		}
		if inFence {
			continue
		}
		if d, ok := swallowedTag(line); ok {
			out = append(out, d)
		}
	}
	return out
}

// swallowedTag is Regex("""^@(param|property)\s+\[?([^\s\[\]]+)]?""").find(line).
func swallowedTag(line string) (docDecl, bool) {
	const javaSpace = " \t\n\x0b\x0c\r"
	rest, ty := "", declParam
	if r, ok := strings.CutPrefix(line, "@param"); ok {
		rest = r
	} else if r, ok := strings.CutPrefix(line, "@property"); ok {
		rest, ty = r, declProperty
	} else {
		return docDecl{}, false
	}
	after := strings.TrimLeft(rest, javaSpace)
	if len(after) == len(rest) {
		return docDecl{}, false
	}
	nameStart := strings.TrimPrefix(after, "[")
	n := strings.IndexAny(nameStart, javaSpace+"[]")
	if n < 0 {
		n = len(nameStart)
	}
	if n == 0 {
		return docDecl{}, false
	}
	return docDecl{nameStart[:n], ty}, true
}

func (r *outdatedDocumentation) typeParameterDeclarations(t *Tree, owner NodeID) []docDecl {
	if !r.matchTypeParameters {
		return nil
	}
	var out []docDecl
	if list := child(t, owner, TYPE_PARAMETER_LIST); list != none {
		for _, p := range childrenOfKind(t, list, TYPE_PARAMETER) {
			if n, ok := name(t, p); ok {
				out = append(out, docDecl{n, declParam})
			}
		}
	}
	return out
}

func (r *outdatedDocumentation) classDeclarations(t *Tree, class NodeID) []docDecl {
	decls := r.typeParameterDeclarations(t, class)
	if ctor := primaryConstructor(t, class); ctor != none {
		decls = append(decls, r.valueParameterDeclarations(t, valueParameters(t, ctor))...)
	}
	return decls
}

func (r *outdatedDocumentation) valueParameterDeclarations(t *Tree, params []NodeID) []docDecl {
	var out []docDecl
	for _, p := range params {
		n, ok := name(t, p)
		if !ok {
			continue
		}
		ty := declParam
		if isPrimaryConstructorParameter(t, p) && hasValOrVar(t, p) && !isPrivate(t, p) {
			ty = declProperty
			if r.allowParamOnConstructorProperties {
				ty = declAny
			}
		}
		out = append(out, docDecl{n, ty})
	}
	return out
}

func (r *outdatedDocumentation) mismatchReason(doc, element []docDecl) (string, bool) {
	matches := func(d, e docDecl) bool { return e.name == d.name && (e.ty == declAny || e.ty == d.ty) }
	position := func(d docDecl) int {
		for i, e := range element {
			if matches(d, e) {
				return i
			}
		}
		return -1
	}
	names := func(ds []docDecl) string {
		parts := make([]string, len(ds))
		for i, d := range ds {
			parts[i] = "'" + d.name + "'"
		}
		return strings.Join(parts, ", ")
	}
	var invalid []docDecl
	for _, d := range doc {
		if position(d) < 0 {
			invalid = append(invalid, d)
		}
	}
	orderMismatch := false
	if r.matchDeclarationsOrder {
		for i := 1; i < len(doc); i++ {
			if position(doc[i-1]) >= position(doc[i]) {
				orderMismatch = true
			}
		}
	}
	var undocumented []docDecl
	if r.exhaustive && len(doc) != len(element) {
		for _, e := range element {
			found := false
			for _, d := range doc {
				if matches(d, e) {
					found = true
				}
			}
			if !found {
				undocumented = append(undocumented, e)
			}
		}
	}
	switch {
	case len(invalid) > 0:
		return fmt.Sprintf("documented parameters %s are not present in the declaration", names(invalid)), true
	case orderMismatch:
		return "order of documented parameters does not match the declaration order", true
	case len(undocumented) > 0:
		return fmt.Sprintf("parameters %s are not documented", names(undocumented)), true
	}
	return "", false
}
