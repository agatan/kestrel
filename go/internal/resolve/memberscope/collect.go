package memberscope

import "github.com/agatan/ktrs/go/internal/sema"

// Callables collects the members a scope processes by name into a buffer reused across calls.
// A closure appending to a local slice, handed to a scope method, puts both the closure and the
// slice header on the heap on every call; a Callables allocates its closure once and its buffer
// only to grow it. A result is valid until the next call on the same Callables.
type Callables struct {
	items []sema.CallableSymbol
	add   func(sema.CallableSymbol)
}

func (c *Callables) processor() func(sema.CallableSymbol) {
	if c.add == nil {
		c.add = func(s sema.CallableSymbol) { c.items = append(c.items, s) }
	}
	return c.add
}

// Functions is the functions named name of scope.
func (c *Callables) Functions(scope Scope, name sema.Name) []sema.CallableSymbol {
	c.items = c.items[:0]
	scope.ProcessFunctionsByName(name, c.processor())
	return c.items
}

// Properties is the properties named name of scope.
func (c *Callables) Properties(scope Scope, name sema.Name) []sema.CallableSymbol {
	c.items = c.items[:0]
	scope.ProcessPropertiesByName(name, c.processor())
	return c.items
}
