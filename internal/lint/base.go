package lint

// Base-revision comparison (`--base-ref <git-ref>`): custom rules compare a declaration with
// the same declaration in the base revision of its file (docs/CUSTOM_RULES.md, "Base
// revision"). Declarations of the two revisions are matched by a stable key (declarationKey);
// the base file is read and parsed lazily, on the first question a rule asks about it.

import (
	"fmt"
	"strings"

	"github.com/agatan/ktrs/internal/syntax"
	. "github.com/agatan/ktrs/internal/syntax"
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
	// keys are the declarations of the base by declarationKey (the first one of a key).
	keys map[string]NodeID
}

func newBaseFile(path, repoPath string, text []byte) (*baseFile, error) {
	var p syntax.Parser
	tree := new(Tree)
	if err := p.ParseInto(tree, NormalizeLineSeparators(text), syntax.EntryFor(path)); err != nil {
		return nil, err
	}
	b := &baseFile{repoPath: repoPath, tree: tree, keys: map[string]NodeID{}}
	for i := 0; i < tree.Len(); i++ {
		n := NodeID(i)
		if !keyedKinds.Contains(tree.Kind(n)) {
			continue
		}
		if k, ok := declarationKey(tree, n); ok {
			if _, dup := b.keys[k]; !dup {
				b.keys[k] = n
			}
		}
	}
	return b, nil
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
	key, ok := declarationKey(c.Tree, n)
	if !ok {
		return b, none, declUnknown, nil
	}
	if b == nil {
		return nil, none, declNew, nil
	}
	m, ok := b.keys[key]
	if !ok {
		return b, none, declNew, nil
	}
	if normalizedText(c.Tree, n) != normalizedText(b.tree, m) {
		return b, m, declChanged, nil
	}
	return b, m, declUnchanged, nil
}

// keyedKinds are the declaration kinds with a key (declarationKey).
var keyedKinds = NewKindSet(CLASS, OBJECT_DECLARATION, ENUM_ENTRY, TYPEALIAS, PROPERTY, FUN, PRIMARY_CONSTRUCTOR, SECONDARY_CONSTRUCTOR, VALUE_PARAMETER)

// declarationKey is the key that matches a declaration across revisions: the keys of its
// containing declarations (from the package) and its own segment, e.g.
// `com.example.api.FooQuery.search(q,limit)` for a member function and
// `com.example.api.FooQuery.search(q,limit)#limit` for its parameter. Functions and
// constructors include their parameter names (and functions their receiver type), so an
// overload with other parameter names is another declaration. Declarations in lambdas, object
// literals, initializers, accessors and anonymous functions have no key.
func declarationKey(t *Tree, n NodeID) (string, bool) {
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
		ownerKey, ok := declarationKey(t, owner)
		name, named := name(t, n)
		if !ok || !named {
			return "", false
		}
		return ownerKey + "#" + name, true
	}
	seg, ok := keySegment(t, n)
	if !ok {
		return "", false
	}
	prefix, ok := containerKey(t, n)
	if !ok {
		return "", false
	}
	if prefix == "" {
		return seg, true
	}
	return prefix + "." + seg, true
}

// keySegment is a declaration's own part of its key.
func keySegment(t *Tree, n NodeID) (string, bool) {
	params := func() string {
		var names []string
		for _, p := range valueParameters(t, n) {
			names = append(names, nameOf(t, p))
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
func containerKey(t *Tree, n NodeID) (string, bool) {
	// parent() cannot tell the root from no parent: the walk ends at the root (KT_FILE).
	for a, ok := t.ParentOK(n); ok; a, ok = t.ParentOK(a) {
		switch t.Kind(a) {
		case KT_FILE:
			return packageName(t), true
		case CLASS, OBJECT_DECLARATION, ENUM_ENTRY, FUN, PROPERTY, SECONDARY_CONSTRUCTOR:
			return declarationKey(t, a)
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
