package checkers

import (
	"testing"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// The early return of the upper bound check of a call is taken for exactly [Any?] bounds: no
// bounds at all keep the full check's own path.
func TestOnlyNullableAnyBounds(t *testing.T) {
	st := ts.Standard()
	for _, c := range []struct {
		name   string
		bounds []sema.TypeId
		want   bool
	}{
		{"Any?", []sema.TypeId{st.NullableAny}, true},
		{"none", nil, false},
		{"empty", []sema.TypeId{}, false},
		{"Any", []sema.TypeId{st.Any}, false},
		{"Int", []sema.TypeId{st.Int}, false},
		{"Any? & Any?", []sema.TypeId{st.NullableAny, st.NullableAny}, false},
	} {
		if got := onlyNullableAny(c.bounds); got != c.want {
			t.Errorf("%s: onlyNullableAny = %v, want %v", c.name, got, c.want)
		}
	}
}
