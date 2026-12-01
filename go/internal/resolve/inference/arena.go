package inference

import "github.com/agatan/ktrs/go/internal/slab"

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
