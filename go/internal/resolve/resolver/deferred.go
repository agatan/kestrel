package resolver

import (
	"strconv"
	"strings"

	"github.com/agatan/ktrs/go/internal/sema"
)

// Deferred symbol renderings (R24). kotlinc renders the arguments of a diagnostic when it is
// reported, after every phase, so a candidate callable shows its implicit return type even if
// the diagnostic was made while that type was still being computed. Call resolution renders
// its candidates when the diagnostic is made (candidates do not outlive it); a callable whose
// return type is not known yet is rendered as a token, expanded when the diagnostics of the
// file are collected (body.BodyDiagnostics, checkers.FinishFile) or taken from the resolver's
// sink. This also makes the text independent of the order and the goroutine in which
// declarations are resolved.

const deferredPrefix = "\x00R"

// DeferredCallableRendering is the token of RenderSym(r, session, CallableSym(c)) at expansion.
func DeferredCallableRendering(session sema.SessionId, c sema.CallableSymbol) string {
	return deferredToken('c', session, uint32(c))
}

// DeferredSymRendering is the token of RenderSym(r, session, s) at expansion (a class, a
// callable or a type parameter). The type resolver renders the symbols of its diagnostics this
// way: in the parallel TYPES phase, the bounds of another file's type parameters are set by
// that file's walk, so a rendering at report time would depend on which walk ran first; at
// expansion every bound is published.
func DeferredSymRendering(session sema.SessionId, s Sym) string {
	switch {
	case s.Callable != 0:
		return deferredToken('c', session, uint32(s.Callable))
	case s.Class != 0:
		return deferredToken('k', session, uint32(s.Class))
	case s.Param != 0:
		return deferredToken('p', session, uint32(s.Param))
	}
	panic("resolver: deferred rendering of no symbol")
}

func deferredToken(kind byte, session sema.SessionId, id uint32) string {
	return deferredPrefix + string(kind) + strconv.FormatUint(uint64(session), 10) + ":" + strconv.FormatUint(uint64(id), 10) + "\x00"
}

// ExpandDeferredRenderings replaces the tokens of DeferredCallableRendering and
// DeferredSymRendering in s.
func ExpandDeferredRenderings(r *Resolver, s string) string {
	if !strings.Contains(s, deferredPrefix) {
		return s
	}
	var b strings.Builder
	for {
		i := strings.Index(s, deferredPrefix)
		if i < 0 {
			b.WriteString(s)
			return b.String()
		}
		b.WriteString(s[:i])
		rest := s[i+len(deferredPrefix):]
		end := strings.IndexByte(rest, 0)
		sep := strings.IndexByte(rest, ':')
		if end < 0 || sep < 1 || sep > end {
			panic("resolver: malformed deferred rendering in " + strconv.Quote(s))
		}
		kind := rest[0]
		session, err1 := strconv.ParseUint(rest[1:sep], 10, 32)
		id, err2 := strconv.ParseUint(rest[sep+1:end], 10, 32)
		if err1 != nil || err2 != nil {
			panic("resolver: malformed deferred rendering in " + strconv.Quote(s))
		}
		var sym Sym
		switch kind {
		case 'c':
			sym = CallableSym(sema.CallableSymbol(id))
		case 'k':
			sym = ClassSym(sema.ClassSymbol(id))
		case 'p':
			sym = TypeParameterSym(sema.TypeParamId(id))
		default:
			panic("resolver: malformed deferred rendering in " + strconv.Quote(s))
		}
		b.WriteString(RenderSym(r, sema.SessionId(session), sym))
		s = rest[end+1:]
	}
}

// ExpandDeferredArgs expands the deferred renderings of the arguments of ds in place (an
// argument slice with a token is copied first: slices may be shared).
func ExpandDeferredArgs(r *Resolver, ds []Diagnostic) {
	for i := range ds {
		copied := false
		for j, a := range ds[i].Args {
			if !strings.Contains(a, deferredPrefix) {
				continue
			}
			if !copied {
				ds[i].Args = append([]string(nil), ds[i].Args...)
				copied = true
			}
			ds[i].Args[j] = ExpandDeferredRenderings(r, a)
		}
	}
}
