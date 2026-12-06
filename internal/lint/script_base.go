package lint

// The natives of ctx.base, ctx.isNew and ctx.isChanged (base-revision comparison, base.go).
// Nodes of the base file are ids of its own tree (BaseNode in the prelude).

import (
	"github.com/dop251/goja"

	. "github.com/agatan/ktrs/internal/syntax"
)

func (e *scriptEngine) baseNatives(set func(string, func(goja.FunctionCall) goja.Value), node func(goja.FunctionCall, int) NodeID) {
	vm := e.vm
	// A base revision that cannot be read fails the rule run (never a silent pass).
	load := func() *baseFile {
		b, given, err := e.file.baseOf()
		if err != nil {
			panic(vm.NewGoError(err))
		}
		if !given {
			return nil
		}
		return b
	}
	loaded := func() *baseFile {
		b := load()
		if b == nil {
			panic(vm.NewTypeError("the file has no base version"))
		}
		return b
	}
	bnode := func(c goja.FunctionCall) (*baseFile, NodeID) {
		b := loaded()
		v := c.Argument(0).ToInteger()
		if v < 0 || v >= int64(b.tree.Len()) {
			panic(vm.NewTypeError("invalid base node %d", v))
		}
		return b, NodeID(v)
	}
	status := func(c goja.FunctionCall) (NodeID, declStatus) {
		_, m, st, err := e.file.baseDeclaration(node(c, 0))
		if err != nil {
			panic(vm.NewGoError(err))
		}
		return m, st
	}
	// -1: no base revision given, 0: the base has no such file, 1: it has.
	set("baseState", func(goja.FunctionCall) goja.Value {
		_, given, err := e.file.baseOf()
		switch {
		case err != nil:
			panic(vm.NewGoError(err))
		case !given:
			return vm.ToValue(-1)
		case e.file.base == nil:
			return vm.ToValue(0)
		}
		return vm.ToValue(1)
	})
	set("basePath", func(goja.FunctionCall) goja.Value { return vm.ToValue(loaded().repoPath) })
	set("basePackage", func(goja.FunctionCall) goja.Value { return vm.ToValue(packageName(loaded().tree)) })
	set("baseFind", func(c goja.FunctionCall) goja.Value {
		m, _ := status(c)
		return vm.ToValue(optNode(m))
	})
	set("isNew", func(c goja.FunctionCall) goja.Value {
		_, st := status(c)
		return vm.ToValue(st == declNew)
	})
	set("isChanged", func(c goja.FunctionCall) goja.Value {
		_, st := status(c)
		return vm.ToValue(st == declNew || st == declChanged)
	})
	set("baseKind", func(c goja.FunctionCall) goja.Value {
		b, n := bnode(c)
		return vm.ToValue(int64(b.tree.Kind(n)))
	})
	set("baseText", func(c goja.FunctionCall) goja.Value {
		b, n := bnode(c)
		return vm.ToValue(b.tree.Str(n))
	})
	set("baseRange", func(c goja.FunctionCall) goja.Value {
		b, n := bnode(c)
		return vm.NewArray(int64(b.tree.Start(n)), int64(b.tree.End(n)))
	})
	set("baseName", func(c goja.FunctionCall) goja.Value {
		b, n := bnode(c)
		if s, ok := name(b.tree, n); ok {
			return vm.ToValue(s)
		}
		// As Node.name.
		return goja.Undefined()
	})
	set("baseParent", func(c goja.FunctionCall) goja.Value {
		b, n := bnode(c)
		if p, ok := b.tree.ParentOK(n); ok {
			return vm.ToValue(int64(p))
		}
		return vm.ToValue(-1)
	})
	set("baseChildren", func(c goja.FunctionCall) goja.Value {
		b, n := bnode(c)
		var out []any
		for ch := range children(b.tree, n) {
			if !b.tree.Kind(ch).IsTrivia() {
				out = append(out, int64(ch))
			}
		}
		return vm.NewArray(out...)
	})
}
