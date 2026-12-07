package harness

// The bodies dump of the body resolution differential tests (kestrel-oracle bodies): see
// crates/kestrel_oracle/src/body_dump.rs for the format.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/resolve/resolver"
)

var positioningNames = [...]string{"Default", "ReferencedNameByQualified", "ReferenceByQualified", "ImportLastName", "ImportAlias",
	"TypeArgumentListOrSelf", "SelectorByQualified", "ImportSegmentFromLast", "TypeArgumentListOfQualifierPart", "EqOrLastChild", "Strategy",
	"SyntaxError"}

// dumpPositioning is the Rust Debug form of a Positioning.
func dumpPositioning(p resolver.Positioning) string {
	switch p.Kind {
	case resolver.PositionImportSegmentFromLast:
		return fmt.Sprintf("ImportSegmentFromLast(%d)", p.N)
	case resolver.PositionStrategy:
		return "Strategy(" + p.Strategy.String() + ")"
	}
	return positioningNames[p.Kind]
}

// BodyPanic is a panic of body resolution (rendered as panic in the dump).
type BodyPanic struct {
	File  string
	Value any
}

func (p *BodyPanic) Error() string { return fmt.Sprintf("%s: panic: %v", p.File, p.Value) }
