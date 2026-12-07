// Package library is the symbols of binary libraries: a port of
// compiler/fir/fir-deserialization and the JVM parts of compiler/fir/fir-jvm
// (JvmClassFileBasedSymbolProvider, JvmBinaryAnnotationDeserializer,
// FirJvmBuiltinsSymbolProvider) of kotlinc 2.4.21 (Kotlin project, Apache License 2.0), via
// crates/kestrel_resolve/src/library.
//
// # Provider order (kotlinc, JVM module)
//
// A source session has, in this order (first class wins, callables are concatenated): the
// module's Kotlin sources, plugin-generated declarations and its Java sources; the library
// session's JvmLibraryProvider (JvmClassFileBasedSymbolProvider: one provider for the whole
// classpath, each class id resolving to the first class file on it; a file with Kotlin
// metadata is deserialized here, one without is a Java class handed to the JavaClassFinder of
// the same provider), then BuiltinsProvider (FirJvmBuiltinsSymbolProvider: the
// .kotlin_builtins found on the classpath, then the bundled fallback); and the shared library
// session's synthetic function interfaces and OptionalAnnotationClassesProvider. So kotlin.Unit
// (which has a class file in kotlin-stdlib) comes from its class file, while kotlin.Any or
// kotlin.collections.List (no class files) come from the built-ins, as in kotlinc.
//
// # Caching
//
// Deserialized classes and package parts are cached process-wide by (classpath root, JVM
// internal name, options), so sessions whose classpaths resolve a class to the same jar share
// one symbol. Each provider memoizes its own lookups, which depend on its classpath order.
//
// # Deviations from kotlinc
//
//   - Files that upstream finds through the classpath while reading one class (Outer$Nested,
//     $DefaultImpls, the multifile facade holding constants, Container annotation classes) are
//     read from the root of the class, which keeps the process-wide cache sound; compilers
//     always emit them into the same output.
//   - KDoc, version requirements, compiler-plugin metadata, function type kinds registered by
//     compiler plugins and the serialization plugin's property order are not loaded.
//   - Data without a field in the sema symbols is kept in side tables (extras.go).
package library

import (
	"fmt"

	"github.com/agatan/kestrel/internal/jvm/metadata"
)

// Options are the language settings that change what is deserialized (part of every cache
// key).
type Options struct {
	// LanguageVersion is -language-version as (major, minor).
	LanguageVersion [2]int32
	// Compiler gives the metadata reading rules (MetadataVersion.INSTANCE).
	Compiler metadata.Compiler
}

// DefaultOptions are kotlinc 2.4.21's: LanguageVersion.LATEST_STABLE 2.4.
func DefaultOptions() Options {
	return Options{LanguageVersion: [2]int32{2, 4}, Compiler: metadata.Kotlinc2421}
}

// RustOracleOptions reproduce the Rust kestrel for the differential tests: language version 2.5
// and MetadataVersion::INSTANCE 2.5.0 (R5 of docs/GO_REWRITE.md).
func RustOracleOptions() Options {
	return Options{LanguageVersion: [2]int32{2, 5}, Compiler: metadata.RustOracle}
}

// annotationsInMetadata is LanguageFeature.AnnotationsInMetadata (since 2.4).
func (o Options) annotationsInMetadata() bool {
	return o.LanguageVersion[0] > 2 || (o.LanguageVersion[0] == 2 && o.LanguageVersion[1] >= 4)
}

// metadataVersion is LanguageVersion.toMetadataVersion().
func (o Options) metadataVersion() metadata.MetadataVersion {
	return metadata.NewMetadataVersion([]int32{o.LanguageVersion[0], o.LanguageVersion[1], 0}, false)
}

// Error is a library file that could not be read or deserialized. The lookup that hit it
// returns nothing (upstream throws); providers keep every error for reporting (Errors).
type Error struct {
	// File is root#<key>!/path of the file.
	File    string
	Message string
}

func (e *Error) Error() string { return e.File + ": " + e.Message }

// deserializeError is a failure while turning metadata into symbols (malformed protobuf
// references, missing required types, ...). Upstream throws; it fails the class or package
// part being loaded and is reported by the provider.
type deserializeError struct{ msg string }

func (e *deserializeError) Error() string { return e.msg }

func fail(format string, args ...any) error {
	return &deserializeError{fmt.Sprintf(format, args...)}
}
