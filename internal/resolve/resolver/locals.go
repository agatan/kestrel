package resolver

// The hooks of body resolution the header layer reads (body/locals.rs): local classes are
// registered by body resolution (fixed-symbol lookup tags), and a class whose supertypes body
// resolution is computing answers no supertypes while re-entered. Body resolution is ported in
// a later part; until then no local class exists.

import (
	"sync"

	"github.com/agatan/kestrel/internal/sema"
)

var localClasses sync.Map // sema.ClassId -> sema.ClassSymbol

// RegisterLocalClass records a local class symbol created by body resolution.
func RegisterLocalClass(id sema.ClassId, c sema.ClassSymbol) { localClasses.LoadOrStore(id, c) }

// localClass is body::locals::local_class.
func localClass(id sema.ClassId) (sema.ClassSymbol, bool) {
	v, ok := localClasses.Load(id)
	if !ok {
		return 0, false
	}
	return v.(sema.ClassSymbol), true
}

// IsResolvingLocalSupertypesHook is body::locals::is_resolving_local_supertypes (the supertypes
// of local classes are resolved by body resolution, which installs the hook).
var IsResolvingLocalSupertypesHook = func(sema.ClassSymbol) bool { return false }

func isResolvingLocalSupertypes(c sema.ClassSymbol) bool { return IsResolvingLocalSupertypesHook(c) }
