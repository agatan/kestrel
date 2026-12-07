package typesystem

import (
	"sync"

	. "github.com/agatan/kestrel/internal/sema"
)

// MapEnv is an Env over a fixed set of classes and type aliases (tests and the differential
// type system scripts). Add classes before using it from several goroutines.
type MapEnv struct {
	mu       sync.RWMutex
	classes  map[ClassId]mapClass
	aliases  map[ClassId]TypeId
	Features func(LanguageFeature) bool // nil: every feature
	cache    *CorrespondingSupertypesCache
}

type mapClass struct {
	info       ClassInfo
	params     []TypeParamId
	supertypes []TypeId
}

func NewMapEnv() *MapEnv {
	return &MapEnv{classes: map[ClassId]mapClass{}, aliases: map[ClassId]TypeId{}, cache: NewCorrespondingSupertypesCache()}
}

func (e *MapEnv) AddClass(id ClassId, info ClassInfo, params []TypeParamId, supertypes []TypeId) {
	e.mu.Lock()
	e.classes[id] = mapClass{info, params, supertypes}
	e.mu.Unlock()
}

func (e *MapEnv) AddAlias(id ClassId, expansion TypeId) {
	e.mu.Lock()
	e.aliases[id] = expansion
	e.mu.Unlock()
}

func (e *MapEnv) ClassInfo(class ClassId) (ClassInfo, bool) {
	e.mu.RLock()
	defer e.mu.RUnlock()
	if c, ok := e.classes[class]; ok {
		return c.info, true
	}
	if _, ok := e.aliases[class]; ok {
		return ClassInfo{Like: ClassLikeKind{Tag: LikeTypeAlias}, Status: Status{Visibility: Public, Modality: Final}}, true
	}
	return ClassInfo{}, false
}

func (e *MapEnv) ClassTypeParameters(class ClassId) []TypeParamId {
	e.mu.RLock()
	defer e.mu.RUnlock()
	return e.classes[class].params
}

func (e *MapEnv) ClassSupertypes(class ClassId) ([]TypeId, bool) {
	e.mu.RLock()
	defer e.mu.RUnlock()
	if c, ok := e.classes[class]; ok {
		return c.supertypes, true
	}
	if a, ok := e.aliases[class]; ok {
		return []TypeId{a}, true
	}
	return nil, false
}

func (e *MapEnv) ExpandTypeAlias(t TypeId) (TypeId, bool) {
	d := t.Value()
	if d.Kind != KClass {
		return 0, false
	}
	e.mu.RLock()
	expansion, ok := e.aliases[d.Class]
	e.mu.RUnlock()
	if !ok {
		return 0, false
	}
	if d.Nullable {
		return expansion.WithMarkedNullable(true), true
	}
	return expansion, true
}

func (e *MapEnv) TypeParameterBounds(p TypeParamId) []TypeId {
	if b, ok := p.Data().Bounds.Get(); ok {
		return b
	}
	return []TypeId{standardTypes.NullableAny}
}

func (e *MapEnv) SupportsFeature(f LanguageFeature) bool { return e.Features == nil || e.Features(f) }

func (e *MapEnv) CorrespondingSupertypesCache() *CorrespondingSupertypesCache { return e.cache }
