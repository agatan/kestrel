package checkers

import ts "github.com/agatan/kestrel/internal/sema/typesystem"

// Features read by checkers the Rust port does not have (features_gen.go is generated from it).
var (
	FeatureAllowCallingJavaOpenSealedClassConstructor      = Feature{Name: "AllowCallingJavaOpenSealedClassConstructor", Since: ts.LanguageVersion{Major: 2, Minor: 3}, HasSince: true}
	FeatureProperExhaustivenessCheckForJavaOpenSealedClass = Feature{Name: "ProperExhaustivenessCheckForJavaOpenSealedClass", Since: ts.LanguageVersion{Major: 2, Minor: 4}, HasSince: true}
)

// FeatureUnnamedLocalVariables has no release version (experimental in 2.4.21).
var FeatureUnnamedLocalVariables = Feature{Name: "UnnamedLocalVariables"}
