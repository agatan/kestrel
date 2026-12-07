package harness

import (
	"fmt"
	"strconv"

	"github.com/agatan/kestrel/internal/syntax"
	"github.com/agatan/kestrel/internal/syntax/ast"
)

// out is the AST dump buffer: `<node> <Type.accessor> <value>` per line, values formatted as in
// crates/kestrel_oracle/src/dv.rs.
type out struct{ b []byte }

func (o *out) head(i int, name string) {
	o.b = strconv.AppendInt(o.b, int64(i), 10)
	o.b = append(o.b, ' ')
	o.b = append(o.b, name...)
	o.b = append(o.b, ' ')
}

type noder interface{ Node() syntax.NodeID }

func (o *out) value(v any) {
	switch v := v.(type) {
	case bool:
		o.b = strconv.AppendBool(o.b, v)
	case string:
		o.b = strconv.AppendInt(o.b, int64(len(v)), 10)
		o.b = append(o.b, ':')
		o.b = append(o.b, v...)
	case syntax.NodeID:
		o.b = strconv.AppendUint(o.b, uint64(v), 10)
	case syntax.Kind:
		o.b = append(o.b, v.String()...)
	case noder:
		o.b = strconv.AppendUint(o.b, uint64(v.Node()), 10)
	case fmt.Stringer:
		o.b = append(o.b, v.String()...)
	default:
		panic(fmt.Sprintf("astdump: no format for %T", v))
	}
}

func opt[T any](o *out, i int, name string) func(T, bool) {
	return func(v T, ok bool) {
		o.head(i, name)
		if ok {
			o.value(v)
		} else {
			o.b = append(o.b, '-')
		}
		o.b = append(o.b, '\n')
	}
}

func (o *out) list(n int, at func(int) any) {
	o.b = append(o.b, '[')
	for i := range n {
		if i > 0 {
			o.b = append(o.b, ',')
		}
		o.value(at(i))
	}
	o.b = append(o.b, ']')
}

func seq[T ~uint32](o *out, i int, name string) func(ast.Seq[T]) {
	return func(s ast.Seq[T]) {
		xs := s.Collect(nil)
		o.head(i, name)
		o.list(len(xs), func(j int) any { return xs[j] })
		o.b = append(o.b, '\n')
	}
}
