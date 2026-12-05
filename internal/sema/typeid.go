package sema

// The layout of a TypeId (32 bits). Today every type is interned in the global type table and
// its id is the table index: tag 0. The four upper bits are reserved for ids that encode a type
// without the table (planned; see docs/GO_REWRITE.md, "Zero-base plan, P0"):
//
//	tag 0x0       [0000][global index:28]                  interned (0: none), the only tag in use
//	tag 0x1       [0001][nullability:2][type variable:26]  a type variable type without attributes
//	tag 0x2       [0010][stub kind:2][nullability:2][type variable:24]  a stub type likewise
//	tag 0x3-0x7   reserved
//	tag 0x8-0xF   ids local to an inference region (bit 31); layout open: the P0 counters showed
//	              that one 15-bit region id per resolved body would cover only about 1.6 times
//	              the bodies of Exposed, so region ids must be reusable (with a generation check)
//
// A directly encoded type is canonical: a type that can be encoded must never be interned too,
// or id equality would stop meaning type equality.
const (
	TypeIdTagShift  = 28
	TypeIdIndexMask = 1<<TypeIdTagShift - 1

	TypeIdTagGlobal       = 0x0
	TypeIdTagTypeVariable = 0x1
	TypeIdTagStub         = 0x2
	// TypeIdLocalBit marks an id local to an inference region.
	TypeIdLocalBit = 1 << 31
)

// The global table never hands out an id with a tag: its capacity is the index space of tag 0.
const _ = uint32(TypeIdIndexMask + 1 - maxChunks*chunkSize)
const _ = uint32(maxChunks*chunkSize - (TypeIdIndexMask + 1))

// Tag is the tag of the id (TypeIdTagGlobal for every id today).
func (t TypeId) Tag() uint32 { return uint32(t) >> TypeIdTagShift }

// IsGlobal reports whether the id is an index of the global type table.
func (t TypeId) IsGlobal() bool { return uint32(t)>>TypeIdTagShift == TypeIdTagGlobal }
