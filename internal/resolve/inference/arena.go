package inference

import "github.com/agatan/kestrel/internal/slab"

// Arena allocates the objects of the constraint systems one worker creates (systems, their
// constraints and variables) from slabs: candidate systems are made by the hundred per file and
// live about as long as each other. A system created in an arena allocates its constraints
// there too, and systems derived from it share it. Not safe for concurrent use; a nil *Arena
// allocates every object on its own.
type Arena struct {
	systems     slab.Slab[System]
	constraints slab.Slab[Constraint]
	initials    slab.Slab[InitialConstraint]
	variables   slab.Slab[VariableWithConstraints]
}

func (a *Arena) system() *System {
	if a == nil {
		return &System{}
	}
	return a.systems.New()
}

func (a *Arena) constraint() *Constraint {
	if a == nil {
		return &Constraint{}
	}
	return a.constraints.New()
}

func (a *Arena) initial() *InitialConstraint {
	if a == nil {
		return &InitialConstraint{}
	}
	return a.initials.New()
}

func (a *Arena) variable() *VariableWithConstraints {
	if a == nil {
		return &VariableWithConstraints{}
	}
	return a.variables.New()
}

// ArenaMark is a position of an Arena (Mark, Reset).
type ArenaMark struct{ systems, constraints, initials, variables slab.Mark }

// Mark is the current position of the arena.
func (a *Arena) Mark() ArenaMark {
	return ArenaMark{a.systems.Mark(), a.constraints.Mark(), a.initials.Mark(), a.variables.Mark()}
}

// Reset frees the objects allocated since m (slab.Slab.Reset): none may be used again.
func (a *Arena) Reset(m ArenaMark) {
	a.systems.Reset(m.systems)
	a.constraints.Reset(m.constraints)
	a.initials.Reset(m.initials)
	a.variables.Reset(m.variables)
}
