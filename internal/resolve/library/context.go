package library

// Port of FirDeserializationContext (FirMemberDeserializer.kt) via
// crates/kestrel_resolve/src/library/context.rs: the session data is replaced by env, name
// lookups go through a per-deserialization cache (names).

import (
	"strings"

	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/sema"
)

// env is what upstream reads from the session while deserializing (the declaration origin).
type env struct {
	origin sema.Origin
}

// names is a NameResolver with memoized getName / getClassId (both intern). One
// deserialization uses it from one goroutine.
type names struct {
	nr       metadata.NameResolver
	names    map[int32]sema.Name
	classIDs map[int32]sema.ClassId
}

func newNames(nr metadata.NameResolver) *names {
	return &names{nr: nr, names: map[int32]sema.Name{}, classIDs: map[int32]sema.ClassId{}}
}

// str is getString; the result may alias the metadata strings (clone what is kept).
func (n *names) str(index int32) (string, error) { return n.nr.String(index) }

// name is getName.
func (n *names) name(index int32) (sema.Name, error) {
	if v, ok := n.names[index]; ok {
		return v, nil
	}
	s, err := n.nr.String(index)
	if err != nil {
		return 0, err
	}
	v := sema.NewName(s)
	n.names[index] = v
	return v, nil
}

// qualifiedClassName is getQualifiedClassName.
func (n *names) qualifiedClassName(index int32) (string, error) {
	return n.nr.QualifiedClassName(index)
}

// classID is getClassId.
func (n *names) classID(index int32) (sema.ClassId, error) {
	if v, ok := n.classIDs[index]; ok {
		return v, nil
	}
	s, err := n.nr.QualifiedClassName(index)
	if err != nil {
		return 0, err
	}
	local, err := n.nr.IsLocalClassName(index)
	if err != nil {
		return 0, err
	}
	if s == "" || strings.HasSuffix(s, "/") {
		return 0, fail("empty class name at index %d", index)
	}
	v := sema.ParseClassIdLocal(s, local)
	n.classIDs[index] = v
	return v, nil
}

// context is FirDeserializationContext.
type context struct {
	env   *env
	names *names
	table *metadata.TypeTable
	pkg   sema.FqName
	// relative is the relative name of the containing class (hasRelative false: top level).
	relative    sema.FqName
	hasRelative bool
	types       *typeDeserializer
	annotations annotationDeserializer
	consts      constDeserializer
	// outer are the captured type parameters of outer classes (inner classes, callables).
	outer []sema.TypeParamId
}

// rootContext is createRootContext (createForPackage / createForClass).
func rootContext(e *env, n *names, table *metadata.TypeTable, annotations annotationDeserializer, flexible flexibleTypeFactory,
	consts constDeserializer, pkg sema.FqName, relative sema.FqName, hasRelative bool, typeParameters []proto.TypeParameter) (*context, error) {
	types, err := newTypeDeserializer(n, table, annotations, flexible, typeParameters, nil)
	if err != nil {
		return nil, err
	}
	return &context{env: e, names: n, table: table, pkg: pkg, relative: relative, hasRelative: hasRelative,
		types: types, annotations: annotations, consts: consts}, nil
}

// allTypeParameters are the own type parameters, then the captured outer ones.
func (c *context) allTypeParameters() []sema.TypeParamId {
	own := c.types.ownTypeParameters()
	out := make([]sema.TypeParamId, 0, len(own)+len(c.outer))
	out = append(out, own...)
	return append(out, c.outer...)
}

// child is childContext.
func (c *context) child(typeParameters []proto.TypeParameter, n *names, table *metadata.TypeTable, relative sema.FqName, hasRelative bool,
	annotations annotationDeserializer, consts constDeserializer, capturesTypeParameters bool) (*context, error) {
	types, err := newTypeDeserializer(n, table, annotations, c.types.flexible, typeParameters, c.types)
	if err != nil {
		return nil, err
	}
	child := &context{env: c.env, names: n, table: table, pkg: c.pkg, relative: relative, hasRelative: hasRelative,
		types: types, annotations: annotations, consts: consts}
	if capturesTypeParameters {
		child.outer = c.allTypeParameters()
	}
	return child, nil
}

// childForCallable is childContext(typeParameterProtos, containingDeclarationSymbol) with
// everything else inherited.
func (c *context) childForCallable(typeParameters []proto.TypeParameter) (*context, error) {
	return c.child(typeParameters, c.names, c.table, c.relative, c.hasRelative, c.annotations, c.consts, true)
}

// classID is ClassId(packageFqName, relativeClassName) of the containing class.
func (c *context) classID() (sema.ClassId, bool) {
	if !c.hasRelative {
		return 0, false
	}
	return sema.NewClassId(c.pkg, c.relative, false), true
}

func (c *context) callableID(name sema.Name) sema.CallableId {
	if id, ok := c.classID(); ok {
		return sema.MemberCallableId(id, name)
	}
	return sema.TopLevelCallableId(c.pkg, name)
}
