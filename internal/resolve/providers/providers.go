// Package providers is FirSymbolProvider: class id and top-level callable lookup (port of
// crates/kestrel_resolve/src/providers.rs).
//
// A session's lookup order is FIR's FirCompositeSymbolProvider for a JVM module: its own
// sources, the sources of dependency sessions (in classpath order), the binary libraries
// (classpath order, first wins), then the built-ins.
package providers

import "github.com/agatan/kestrel/internal/sema"

// SymbolProvider is FirSymbolProvider. Implementations are safe for concurrent use.
type SymbolProvider interface {
	// ClassLike is getClassLikeSymbolByClassId: classes, objects, interfaces, enums,
	// annotation classes and type aliases.
	ClassLike(id sema.ClassId) (sema.ClassSymbol, bool)
	// ClassAnnotations are the declaration annotations only. Java providers must not enhance
	// a class header here: enhancement itself resolves meta-annotations.
	ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool)
	// TopLevelCallables is getTopLevelCallableSymbolsTo: the top-level functions and
	// properties named name in pkg, appended to dst.
	TopLevelCallables(dst []sema.CallableSymbol, pkg sema.FqName, name sema.Name) []sema.CallableSymbol
	// HasPackage is hasPackage (qualifier resolution).
	HasPackage(pkg sema.FqName) bool
	// JdkModuleOfPackage: for a package (internal form, sun/awt/image) that the classpath root
	// with this key provides from a JDK image, the Java module owning it and whether that
	// module exports it to every module.
	JdkModuleOfPackage(root uint32, pkg string) (module string, exported, ok bool)
}

// ClassAnnotationsOf is the default ClassAnnotations: those of the class-like symbol.
func ClassAnnotationsOf(p SymbolProvider, id sema.ClassId) ([]sema.AnnotationValue, bool) {
	c, ok := p.ClassLike(id)
	if !ok {
		return nil, false
	}
	a, _ := c.Data().Annotations.Get()
	return a, true
}

// Composite is FirCompositeSymbolProvider: the first class wins, callables are concatenated.
type Composite []SymbolProvider

func (c Composite) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	for _, p := range c {
		if s, ok := p.ClassLike(id); ok {
			return s, true
		}
	}
	return 0, false
}

func (c Composite) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	for _, p := range c {
		if a, ok := p.ClassAnnotations(id); ok {
			return a, true
		}
	}
	return nil, false
}

func (c Composite) TopLevelCallables(dst []sema.CallableSymbol, pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	for _, p := range c {
		dst = p.TopLevelCallables(dst, pkg, name)
	}
	return dst
}

func (c Composite) HasPackage(pkg sema.FqName) bool {
	for _, p := range c {
		if p.HasPackage(pkg) {
			return true
		}
	}
	return false
}

func (c Composite) JdkModuleOfPackage(root uint32, pkg string) (string, bool, bool) {
	for _, p := range c {
		if m, e, ok := p.JdkModuleOfPackage(root, pkg); ok {
			return m, e, true
		}
	}
	return "", false, false
}
