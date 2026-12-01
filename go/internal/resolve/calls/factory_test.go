package calls

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/resolve/inference"
)

// sessionProbeHost is a Host whose inference session the test switches; only InferenceSession
// is called.
type sessionProbeHost struct {
	Host
	session *InferenceSession
	asked   int
}

func (h *sessionProbeHost) InferenceSession() *InferenceSession {
	h.asked++
	return h.session
}

// R86 review: like the lazy Candidate.system reading bodyResolveContext.inferenceSession, the
// candidate asks for the session's base storage when its system is created, not when the
// candidate is.
func TestCandidateSessionBaseReadsCurrentSession(t *testing.T) {
	h := &sessionProbeHost{}
	f := &CandidateFactory{baseSystem: (&inference.Components{}).NewSystem(nil)}
	for _, withPCLA := range []bool{true, false} {
		h.asked = 0
		c := &Candidate{}
		setSessionBase(h, f, c, withPCLA)
		if h.asked != 0 {
			t.Fatalf("withPCLA=%v: the inference session was read %d times at candidate creation", withPCLA, h.asked)
		}
		// A session entered after the candidate was created (completed: no base) is the one asked.
		h.session = &InferenceSession{Delegate: &DelegateSession{wasCompletionRun: true}}
		if base := c.sessionBase(); base != nil {
			t.Errorf("withPCLA=%v: base %v from a completed delegate session", withPCLA, base)
		}
		if h.asked != 1 {
			t.Errorf("withPCLA=%v: the inference session was read %d times at system creation, want 1", withPCLA, h.asked)
		}
		h.session = nil
	}
}
