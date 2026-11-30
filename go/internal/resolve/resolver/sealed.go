package resolver

// Port of phases/sealed.rs: SEALED_CLASS_INHERITORS (InheritorsCollector over the files of a
// session, then InheritorsTransformer).

import (
	"github.com/agatan/ktrs/go/internal/hir"
	"github.com/agatan/ktrs/go/internal/sema"
)

type inheritors struct {
	ids  []sema.ClassId
	seen map[sema.ClassId]bool
}

// ResolveSealedOfSession runs the phase for one session.
func ResolveSealedOfSession(r *Resolver, session sema.SessionId) {
	s := r.Session(session)
	m := map[sema.ClassSymbol]*inheritors{}
	var order []sema.ClassSymbol
	for fi, file := range s.Sources.Files {
		for _, d := range file.Declarations {
			visitSealed(r, session, file, &s.Sources.FileSymbols[fi], d, m, &order)
		}
	}
	for _, c := range order {
		var ids []sema.ClassId
		if x, ok := m[c]; ok {
			ids = x.ids
			delete(m, c)
		}
		mustSet(&c.Data().SealedInheritors, ids, "sealed inheritors")
	}
}

type inheritorsMap = map[sema.ClassSymbol]*inheritors

func visitSealed(r *Resolver, session sema.SessionId, file *hir.File, syms *FileSymbols, d sema.DeclId, m inheritorsMap, order *[]sema.ClassSymbol) {
	c, ok := file.Arena.Decl(d).Kind.(*hir.ClassDecl)
	if !ok {
		return
	}
	for _, x := range c.Declarations {
		visitSealed(r, session, file, syms, x, m, order)
	}
	s := syms.Get(d)
	if s.Kind != DeclClass {
		return
	}
	sym := s.Class
	if r.Modality(sym) == sema.Sealed {
		inheritorsEntry(m, sym)
		*order = append(*order, sym)
	}
	for _, t := range r.Supertypes(sym) {
		parent, ok := extractClass(r, session, t)
		if !ok || r.Modality(parent) != sema.Sealed || parent.ClassId().Package() != sym.ClassId().Package() {
			continue
		}
		x := inheritorsEntry(m, parent)
		if id := sym.ClassId(); !x.seen[id] {
			x.seen[id] = true
			x.ids = append(x.ids, id)
		}
	}
}

func inheritorsEntry(m inheritorsMap, c sema.ClassSymbol) *inheritors {
	x, ok := m[c]
	if !ok {
		x = &inheritors{seen: map[sema.ClassId]bool{}}
		m[c] = x
	}
	return x
}

// extractClass is extractClassFromTypeRef. Aliases expanding to each other (binaries; the
// SUPERTYPES phase breaks the loops of sources) extract no class.
func extractClass(r *Resolver, session sema.SessionId, t sema.TypeId) (sema.ClassSymbol, bool) {
	var aliases []sema.ClassSymbol
	for {
		if t.Kind() != sema.KClass {
			return 0, false
		}
		sym, ok := r.ClassLike(session, t.ClassId())
		if !ok {
			return 0, false
		}
		switch sym.Data().Like.Tag {
		case sema.LikeClass:
			return sym, true
		case sema.LikeTypeAlias:
			for _, a := range aliases {
				if a == sym {
					return 0, false
				}
			}
			aliases = append(aliases, sym)
			x, ok := r.AliasExpansion(sym)
			if !ok {
				return 0, false
			}
			t = x
			continue
		}
		return 0, false
	}
}
