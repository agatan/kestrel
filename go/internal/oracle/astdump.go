package oracle

import (
	"bytes"
	"fmt"
	"strconv"

	"github.com/agatan/ktrs/go/internal/syntax"
	"github.com/agatan/ktrs/go/internal/syntax/ast"
)

// out is the AST dump buffer: `<node> <Type.accessor> <value>` per line, values formatted as in
// crates/ktrs_oracle/src/dv.rs.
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

func val[T any](o *out, i int, name string) func(T) {
	return func(v T) {
		o.head(i, name)
		o.value(v)
		o.b = append(o.b, '\n')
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

func slice[T any](o *out, i int, name string) func([]T) {
	return func(xs []T) {
		o.head(i, name)
		o.list(len(xs), func(j int) any { return xs[j] })
		o.b = append(o.b, '\n')
	}
}

func optSlice[T any](o *out, i int, name string) func([]T, bool) {
	return func(xs []T, ok bool) {
		o.head(i, name)
		if ok {
			o.list(len(xs), func(j int) any { return xs[j] })
		} else {
			o.b = append(o.b, '-')
		}
		o.b = append(o.b, '\n')
	}
}

// ASTDumper is the Go side of `ktrs-oracle ast`.
func ASTDumper() Dumper {
	var p syntax.Parser
	var t syntax.Tree
	p.RustOracleCompat = true
	return func(path string, src, buf []byte) ([]byte, int, error) {
		if err := p.ParseInto(&t, src, syntax.EntryFor(path)); err != nil {
			return buf, 0, err
		}
		o := out{b: buf[:0]}
		dumpAST(&t, &o)
		return o.b, bytes.Count(o.b, []byte{'\n'}), nil
	}
}

// CompareAST compares the AST accessor dumps.
func CompareAST(oracle string, files []string) ([]Mismatch, error) {
	return Compare(oracle, "ast", files, ASTDumper())
}
