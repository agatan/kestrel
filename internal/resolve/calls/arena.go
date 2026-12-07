package calls

import (
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/slab"
)

// Arena allocates the objects of the calls one worker resolves (call infos, candidates, their
// collectors, factories and checker sinks, and the constraint systems in Inference) from
// slabs: a file makes them by the thousand and they live about as long as each other. Not safe
// for concurrent use: a host's arena belongs to its file's worker. A nil *Arena allocates every
// object on its own.
type Arena struct {
	Inference  inference.Arena
	candidates slab.Slab[Candidate]
	sinks      slab.Slab[CheckerSink]
	collectors slab.Slab[CandidateCollector]
	factories  slab.Slab[CandidateFactory]
	callInfos  slab.Slab[CallInfo]
}

// inference is the arena of the constraint systems (nil: the heap).
func (a *Arena) inference() *inference.Arena {
	if a == nil {
		return nil
	}
	return &a.Inference
}

func (a *Arena) candidate() *Candidate {
	if a == nil {
		return &Candidate{}
	}
	return a.candidates.New()
}

func (a *Arena) sink() *CheckerSink {
	if a == nil {
		return &CheckerSink{}
	}
	return a.sinks.New()
}

func (a *Arena) collector() *CandidateCollector {
	if a == nil {
		return &CandidateCollector{}
	}
	return a.collectors.New()
}

func (a *Arena) factory() *CandidateFactory {
	if a == nil {
		return &CandidateFactory{}
	}
	return a.factories.New()
}

func (a *Arena) callInfo() *CallInfo {
	if a == nil {
		return &CallInfo{}
	}
	return a.callInfos.New()
}

// ArenaMark is a position of an Arena (Mark, Reset).
type ArenaMark struct {
	inference                                           inference.ArenaMark
	candidates, sinks, collectors, factories, callInfos slab.Mark
}

// Mark is the current position of the arena.
func (a *Arena) Mark() ArenaMark {
	return ArenaMark{a.Inference.Mark(), a.candidates.Mark(), a.sinks.Mark(), a.collectors.Mark(), a.factories.Mark(), a.callInfos.Mark()}
}

// Reset frees the objects allocated since m (slab.Slab.Reset): none may be used again.
func (a *Arena) Reset(m ArenaMark) {
	a.Inference.Reset(m.inference)
	a.candidates.Reset(m.candidates)
	a.sinks.Reset(m.sinks)
	a.collectors.Reset(m.collectors)
	a.factories.Reset(m.factories)
	a.callInfos.Reset(m.callInfos)
}
