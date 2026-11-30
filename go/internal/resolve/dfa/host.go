// Package dfa will hold the data flow analysis; so far only the identities shared with call
// resolution (crates/ktrs_resolve/src/dfa/host.rs).
package dfa

// ExprRef is the identity of an expression (FIR object identity), allocated by body
// resolution: unique for the lifetime of one analysis and stable across smart-cast rewrapping.
type ExprRef uint32
