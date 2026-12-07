package body

import (
	"fmt"
	"io"
	"slices"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// ReportRetainedBodies writes, by the declaration owning them, the bodies still resident (not
// released by TryEvict) with their raw and resolved expression counts: at the end of the body
// phase, what the release keeps (Wave 3 W3-P0 gate of A2; KESTREL_PERF_COUNTERS).
func ReportRetainedBodies(p *Phase, w io.Writer) {
	type count struct{ bodies, raw, resolved int }
	byKind := map[string]*count{}
	add := func(kind string, file sema.FileId, h *hir.File, code *hir.Code) {
		if code == nil || code.Body == 0 {
			return
		}
		i := code.Body.Idx()
		if h.Bodies[i].Released {
			return
		}
		c := byKind[kind]
		if c == nil {
			c = &count{}
			byKind[kind] = c
		}
		c.bodies++
		c.raw += len(h.Bodies[i].Exprs)
		if r := p.fileBodies(file).bodies[i].Load(); r != nil && r != releasedBody {
			c.resolved += len(r.Arena.Exprs)
		}
	}
	for _, s := range p.R.Sessions {
		for _, h := range s.Sources.Files {
			for i := range h.Arena.Decls {
				switch k := h.Arena.Decls[i].Kind.(type) {
				case *hir.FunctionDecl:
					kind := "function"
					if k.Contract != nil {
						kind = "function (legacy contract)"
					}
					add(kind, h.Id, h, k.Body)
				case *hir.ConstructorDecl:
					add("constructor delegated call", h.Id, h, k.DelegatedCall)
					add("constructor", h.Id, h, k.Body)
				case *hir.PropertyDecl:
					add("property initializer", h.Id, h, k.Initializer)
					add("property delegate", h.Id, h, k.Delegate)
				case *hir.AccessorDecl:
					add("accessor", h.Id, h, k.Body)
				case *hir.BackingFieldDecl:
					add("backing field initializer", h.Id, h, k.Initializer)
				case *hir.FieldDecl:
					add("field initializer", h.Id, h, &k.Initializer)
				case *hir.ValueParameterDecl:
					add("parameter default", h.Id, h, k.DefaultValue)
				case *hir.EnumEntryDecl:
					add("enum entry", h.Id, h, k.Initializer)
				case *hir.AnonymousInitializerDecl:
					add("anonymous initializer", h.Id, h, k.Body)
				}
			}
		}
	}
	kinds := make([]string, 0, len(byKind))
	for k := range byKind {
		kinds = append(kinds, k)
	}
	slices.SortFunc(kinds, func(a, b string) int { return byKind[b].raw + byKind[b].resolved - byKind[a].raw - byKind[a].resolved })
	fmt.Fprintln(w, "perfcounters: wave 3 gates: bodies resident at the end of the body phase (by owner: bodies, raw / resolved expressions)")
	for _, k := range kinds {
		c := byKind[k]
		fmt.Fprintf(w, "  %-28s %7d bodies %9d raw %9d resolved\n", k, c.bodies, c.raw, c.resolved)
	}
	other := struct{ bodies, raw int }{}
	for _, s := range p.R.Sessions {
		for _, h := range s.Sources.Files {
			for i := range h.Bodies {
				if !h.Bodies[i].Released {
					other.bodies++
					other.raw += len(h.Bodies[i].Exprs)
				}
			}
		}
	}
	fmt.Fprintf(w, "  all resident (with annotation arguments and others) %d bodies %d raw\n", other.bodies, other.raw)
}
