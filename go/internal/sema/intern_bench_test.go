package sema

import "testing"

func BenchmarkInternLookup(b *testing.B) {
	list := ParseClassId("kotlin/collections/List")
	s := ClassType(ParseClassId("kotlin/String"), nil, false)
	args := []Projection{OutOf(s)}
	ClassType(list, args, false)
	b.ReportAllocs()
	for b.Loop() {
		ClassType(list, args, false)
	}
}

func BenchmarkInternInsert(b *testing.B) {
	list := ParseClassId("kotlin/collections/List")
	b.ReportAllocs()
	for b.Loop() {
		p := AllocTypeParam(KnownIt, Invariant, false)
		ClassType(list, []Projection{OutOf(TypeParameterType(p, false))}, false)
	}
}
