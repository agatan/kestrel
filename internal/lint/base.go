package lint

// Base-revision comparison (`--base-ref <git-ref>`): custom rules compare a declaration with
// the same declaration in the base revision of its file (docs/CUSTOM_RULES.md, "Base
// revision"). Declarations of the two revisions are matched by a stable key (declarationKey);
// the base file is read and parsed lazily, on the first question a rule asks about it.

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/syntax"
	. "github.com/agatan/kestrel/internal/syntax"
)

// BaseRevision supplies the files of the base revision (internal/gitbase).
type BaseRevision interface {
	// File is the base version of the file at path: its path relative to the repository
	// ('/' separators) and its text; ok is false when the base has no such file.
	File(path string) (repoPath string, text []byte, ok bool, err error)
}

// baseFile is the base version of a linted file.
type baseFile struct {
	repoPath string
	tree     *Tree
	keys     declarationIndex
}

// declarationIndex are a file's keyed declarations: by name key (declarationKey) and by typed
// key (declarationKey with parameter types, which tells overloads apart).
type declarationIndex struct {
	byName  map[string][]NodeID
	byTyped map[string]NodeID
}

func indexDeclarations(t *Tree) declarationIndex {
	x := declarationIndex{byName: map[string][]NodeID{}, byTyped: map[string]NodeID{}}
	for i := 0; i < t.Len(); i++ {
		n := NodeID(i)
		if !keyedKinds.Contains(t.Kind(n)) {
			continue
		}
		if k, ok := declarationKey(t, n, false); ok {
			x.byName[k] = append(x.byName[k], n)
		}
		if k, ok := declarationKey(t, n, true); ok {
			if _, dup := x.byTyped[k]; !dup {
				x.byTyped[k] = n
			}
		}
	}
	return x
}

func newBaseFile(path, repoPath string, text []byte) (*baseFile, error) {
	var p syntax.Parser
	tree := new(Tree)
	if err := p.ParseInto(tree, NormalizeLineSeparators(text), syntax.EntryFor(path)); err != nil {
		return nil, err
	}
	return &baseFile{repoPath: repoPath, tree: tree, keys: indexDeclarations(tree)}, nil
}

// baseOf is the base version of the linted file, loaded once: given is false without a base
// revision, b is nil when the base has no such file.
func (c *FileContext) baseOf() (b *baseFile, given bool, err error) {
	if c.baseRev == nil {
		return nil, false, nil
	}
	if !c.baseDone {
		c.baseDone = true
		repoPath, text, ok, err := c.baseRev.File(c.Path)
		switch {
		case err != nil:
			c.baseErr = fmt.Errorf("base revision: %w", err)
		case ok:
			if c.base, err = newBaseFile(c.Path, repoPath, text); err != nil {
				c.baseErr = fmt.Errorf("base revision of %s: %w", repoPath, err)
			}
		}
	}
	return c.base, true, c.baseErr
}

// declStatus is how a declaration compares with the base revision.
type declStatus uint8

const (
	// declUnknown: no base revision is given, or the node is not a keyed declaration.
	declUnknown declStatus = iota
	// declNew: the base has no declaration with the node's key (or no such file).
	declNew
	// declChanged: the base declaration's normalized text differs.
	declChanged
	declUnchanged
)

// baseDeclaration is the declaration of the base with the key of n (none: no such
// declaration, or no base given).
func (c *FileContext) baseDeclaration(n NodeID) (*baseFile, NodeID, declStatus, error) {
	b, given, err := c.baseOf()
	if err != nil || !given {
		return nil, none, declUnknown, err
	}
	key, ok := declarationKey(c.Tree, n, false)
	if !ok {
		return b, none, declUnknown, nil
	}
	if b == nil {
		return nil, none, declNew, nil
	}
	m, ok := c.matchInBase(b, n, key)
	if !ok {
		return b, none, declNew, nil
	}
	if normalizedText(c.Tree, n) != normalizedText(b.tree, m) {
		return b, m, declChanged, nil
	}
	return b, m, declUnchanged, nil
}

// matchInBase is the base declaration of n (name key key). A name key that is unique in both
// revisions matches whatever the parameter types (a changed type is a change); overloads that
// share a name key in either revision are told apart by their parameter types.
func (c *FileContext) matchInBase(b *baseFile, n NodeID, key string) (NodeID, bool) {
	candidates := b.keys.byName[key]
	if len(candidates) == 0 {
		return none, false
	}
	if c.headKeys == nil {
		x := indexDeclarations(c.Tree)
		c.headKeys = &x
	}
	if len(candidates) == 1 && len(c.headKeys.byName[key]) == 1 {
		return candidates[0], true
	}
	typed, ok := declarationKey(c.Tree, n, true)
	if !ok {
		return none, false
	}
	m, ok := b.keys.byTyped[typed]
	return m, ok
}

// keyedKinds are the declaration kinds with a key (declarationKey).
var keyedKinds = NewKindSet(CLASS, OBJECT_DECLARATION, ENUM_ENTRY, TYPEALIAS, PROPERTY, FUN, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, VALUE_PARAMETER)

// declarationKey is the key that matches a declaration across revisions: the keys of its
// containing declarations (from the package) and its own segment, e.g.
// `com.example.api.FooQuery.search(q,limit)` for a member function and
// `com.example.api.FooQuery.search(q,limit)#limit` for its parameter. Functions and
// constructors include their parameter names (and functions their receiver type), so an
// overload with other parameter names is another declaration. typed adds the parameter types
// (`search(q:String,limit:Int?)`) to tell apart overloads with the same parameter names.
// Declarations in lambdas, object literals, initializers, accessors and anonymous functions
// have no key.
func declarationKey(t *Tree, n NodeID, typed bool) (string, bool) {
	if t.Kind(n) == VALUE_PARAMETER {
		list := parent(t, n)
		if list == none || t.Kind(list) != VALUE_PARAMETER_LIST {
			return "", false
		}
		owner := parent(t, list)
		if owner == none {
			return "", false
		}
		switch t.Kind(owner) {
		case FUN, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR:
		default:
			return "", false
		}
		ownerKey, ok := declarationKey(t, owner, typed)
		name, named := name(t, n)
		if !ok || !named {
			return "", false
		}
		return ownerKey + "#" + name, true
	}
	seg, ok := keySegment(t, n, typed)
	if !ok {
		return "", false
	}
	prefix, ok := containerKey(t, n, typed)
	if !ok {
		return "", false
	}
	if prefix == "" {
		return seg, true
	}
	return prefix + "." + seg, true
}

// keySegment is a declaration's own part of its key.
func keySegment(t *Tree, n NodeID, typed bool) (string, bool) {
	params := func() string {
		var names []string
		for _, p := range valueParameters(t, n) {
			s := nameOf(t, p)
			if typed {
				s += ":"
				if r := typeReference(t, p); r != none {
					s += strings.ReplaceAll(normalizedText(t, r), " ", "")
				}
				if isVararg(t, p) {
					s = "vararg " + s
				}
			}
			names = append(names, s)
		}
		return "(" + strings.Join(names, ",") + ")"
	}
	receiver := func() string {
		if r := receiverTypeReference(t, n); r != none {
			return strings.ReplaceAll(normalizedText(t, r), " ", "") + "."
		}
		return ""
	}
	switch t.Kind(n) {
	case CLASS, ENUM_ENTRY, TYPEALIAS:
		return name(t, n)
	case OBJECT_DECLARATION:
		if isObjectLiteral(t, n) {
			return "", false
		}
		if s, ok := name(t, n); ok {
			return s, true
		}
		if isCompanion(t, n) {
			return "Companion", true
		}
		return "", false
	case PROPERTY:
		s, ok := name(t, n)
		return receiver() + s, ok
	case FUN:
		s, ok := name(t, n)
		return receiver() + s + params(), ok
	case PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR:
		return "constructor" + params(), true
	}
	return "", false
}

// containerKey is the key of the declaration containing n (the package for top-level ones).
func containerKey(t *Tree, n NodeID, typed bool) (string, bool) {
	// parent() cannot tell the root from no parent: the walk ends at the root (KT_FILE).
	for a, ok := t.ParentOK(n); ok; a, ok = t.ParentOK(a) {
		switch t.Kind(a) {
		case KT_FILE:
			return packageName(t), true
		case CLASS, OBJECT_DECLARATION, ENUM_ENTRY, FUN, PROPERTY, SECONDARY_CONSTRUCTOR:
			return declarationKey(t, a, typed)
		case OBJECT_LITERAL, LAMBDA_EXPRESSION, FUNCTION_LITERAL, CLASS_INITIALIZER, PROPERTY_ACCESSOR, TYPEALIAS:
			return "", false
		}
	}
	return "", false
}

// normalizedText is the node's text without comments and with every run of whitespace
// between tokens replaced by one space: what `changed:` compares.
func normalizedText(t *Tree, n NodeID) string {
	var b strings.Builder
	end := t.SubtreeEnd(n)
	for d := n; d < end; {
		k := t.Kind(d)
		if k.IsTrivia() {
			d = t.SubtreeEnd(d)
			continue
		}
		if k.IsToken() {
			if b.Len() > 0 {
				b.WriteByte(' ')
			}
			b.WriteString(t.Str(d))
		}
		d++
	}
	return b.String()
}
