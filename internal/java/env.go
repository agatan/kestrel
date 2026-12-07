package java

// Port of crates/kestrel_java/src/env.rs.

import (
	"strings"

	"github.com/agatan/kestrel/internal/sema"
)

// ClassShape is what type construction needs of a class without building its model: the
// type parameters (isRaw), staticness (outer class arguments) and kind.
type ClassShape struct {
	TypeParameters []sema.Name
	IsStatic       bool
	IsInterface    bool
	Visibility     Visibility
}

// BinaryEnv is what building a class file's model asks about other classes.
type BinaryEnv interface {
	ClassExists(id sema.ClassId) (bool, error)
	// ClassShape is nil when there is no such class.
	ClassShape(id sema.ClassId) (*ClassShape, error)
	// BinaryClassMapsInternalName: binary class id exists and its own InnerClasses map
	// internalName to it.
	BinaryClassMapsInternalName(id sema.ClassId, internalName string) (bool, error)
}

// Env is everything building a Java model asks about other classes.
type Env interface {
	BinaryEnv
	// Supertypes are the direct supertypes as Java sees them (ok false: unknown class or a
	// supertype cycle in progress).
	Supertypes(id sema.ClassId) ([]ClassifierType, bool, error)
	IsTypeUseAnnotation(id sema.ClassId) (bool, error)
	ConstantValue(id sema.ClassId, name sema.Name) (*Constant, error)
	DeclaresField(id sema.ClassId, name sema.Name) (bool, error)
	ModulePackages(module string) []sema.FqName
}

// IsValidIdentifier is upstream's Name.isValidIdentifier (JVM names): non-empty, not special,
// without '.', '/' or '\'.
func IsValidIdentifier(name string) bool {
	return name != "" && !strings.HasPrefix(name, "<") && !strings.ContainsAny(name, `./\`)
}
