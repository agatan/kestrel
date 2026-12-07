package harness

// Type system scripts: the Go side of `kestrel-oracle sema` (crates/kestrel_oracle/src/sema_script.rs,
// which documents the language). Both sides print one line per query.

import (
	"fmt"
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

type semaParser struct {
	s   string
	pos int
}

func (p *semaParser) skipWS() {
	for p.pos < len(p.s) && p.s[p.pos] == ' ' {
		p.pos++
	}
}

func (p *semaParser) eat(c byte) bool {
	p.skipWS()
	if p.pos < len(p.s) && p.s[p.pos] == c {
		p.pos++
		return true
	}
	return false
}

func (p *semaParser) word() string {
	p.skipWS()
	start := p.pos
	for p.pos < len(p.s) && !strings.ContainsRune(" <>,()?[]:=", rune(p.s[p.pos])) {
		p.pos++
	}
	return p.s[start:p.pos]
}

func (p *semaParser) atEnd() bool {
	p.skipWS()
	return p.pos >= len(p.s)
}

type semaScript struct {
	env    *ts.MapEnv
	params map[string]sema.TypeParamId
	vars   map[string]sema.TypeId
}

func (s *semaScript) ty(p *semaParser) (sema.TypeId, error) {
	t, err := s.prim(p)
	if err != nil {
		return 0, err
	}
	if p.eat('?') {
		return t.WithMarkedNullable(true), nil
	}
	return t, nil
}

func (s *semaScript) prim(p *semaParser) (sema.TypeId, error) {
	p.skipWS()
	if p.eat('#') {
		n := p.word()
		id, ok := s.params[n]
		if !ok {
			return 0, fmt.Errorf("unknown param %s", n)
		}
		return sema.TypeParameterType(id, false), nil
	}
	if p.eat('$') {
		n := p.word()
		v, ok := s.vars[n]
		if !ok {
			return 0, fmt.Errorf("unknown var %s", n)
		}
		if p.eat('[') {
			i, err := strconv.Atoi(p.word())
			if err != nil {
				return 0, err
			}
			p.eat(']')
			args := v.TypeArguments()
			if i >= len(args) || args[i].Kind == sema.ProjStar {
				return 0, fmt.Errorf("no such argument")
			}
			return args[i].Type, nil
		}
		return v, nil
	}
	switch w := p.word(); w {
	case "ft":
		p.eat('(')
		l, err := s.ty(p)
		if err != nil {
			return 0, err
		}
		p.eat(',')
		u, err := s.ty(p)
		if err != nil {
			return 0, err
		}
		p.eat(')')
		return sema.FlexibleType(l, u), nil
	case "dnn":
		p.eat('(')
		t, err := s.ty(p)
		if err != nil {
			return 0, err
		}
		p.eat(')')
		return sema.DefinitelyNotNullType(t), nil
	case "ilt":
		p.eat('(')
		v, err := strconv.ParseInt(p.word(), 10, 64)
		if err != nil {
			return 0, err
		}
		p.eat(')')
		return ts.CreateIntegerLiteralConstant(v, false, func(sema.TypeId) bool { return true }), nil
	default:
		var args []sema.Projection
		if p.eat('<') {
			for {
				p.skipWS()
				var a sema.Projection
				if p.eat('*') {
					a = sema.StarProjection
				} else {
					save := p.pos
					switch p.word() {
					case "in":
						t, err := s.ty(p)
						if err != nil {
							return 0, err
						}
						a = sema.InOf(t)
					case "out":
						t, err := s.ty(p)
						if err != nil {
							return 0, err
						}
						a = sema.OutOf(t)
					default:
						p.pos = save
						t, err := s.ty(p)
						if err != nil {
							return 0, err
						}
						a = sema.InvariantOf(t)
					}
				}
				args = append(args, a)
				if !p.eat(',') {
					break
				}
			}
			p.eat('>')
		}
		return sema.ClassType(sema.ParseClassId(w), args, false), nil
	}
}

func (s *semaScript) types(p *semaParser) ([]sema.TypeId, error) {
	var v []sema.TypeId
	for !p.atEnd() {
		t, err := s.ty(p)
		if err != nil {
			return nil, err
		}
		v = append(v, t)
	}
	return v, nil
}

func semaConf(name string) (ts.Conf, error) {
	switch name {
	case "local":
		return ts.Conf{Kind: ts.ConfLocalDeclaration}, nil
	case "public_save":
		return ts.SaveAnonymousTypes, nil
	case "public_anon":
		return ts.ApproximateAnonymousTypes, nil
	case "public_local_anon":
		return ts.ApproximateLocalAndAnonymousTypes, nil
	case "incorporation":
		return ts.Conf{Kind: ts.ConfIncorporation}, nil
	case "stub_incorporation":
		return ts.Conf{Kind: ts.ConfStubTypesAwareIncorporation}, nil
	case "subtype_captured":
		return ts.Conf{Kind: ts.ConfSubtypeCapturedTypesApproximation}, nil
	case "internal":
		return ts.Conf{Kind: ts.ConfInternalTypesApproximation}, nil
	case "final":
		return ts.Conf{Kind: ts.ConfFinalApproximationAfterResolutionAndInference}, nil
	case "intermediate":
		return ts.Conf{Kind: ts.ConfIntermediateApproximationToSupertypeAfterCompletionInK2}, nil
	case "type_argument":
		return ts.Conf{Kind: ts.ConfTypeArgumentApproximationAfterCompletionInK2}, nil
	case "backend":
		return ts.Conf{Kind: ts.ConfFrontendToBackendTypesApproximation}, nil
	}
	return ts.Conf{}, fmt.Errorf("unknown configuration %s", name)
}

// query evaluates a query: its output text, and the type for `let` (0 for none).
func (s *semaScript) query(p *semaParser) (string, sema.TypeId, error) {
	c := ts.NewContext(s.env)
	r := func(t sema.TypeId) (string, sema.TypeId, error) { return sema.RenderType(t), t, nil }
	opt := func(t sema.TypeId, ok bool) (string, sema.TypeId, error) {
		if !ok {
			return "none", 0, nil
		}
		return r(t)
	}
	switch q := p.word(); q {
	case "sub", "eq", "strict":
		a, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		b, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		state := c.NewTypeCheckerState(false, false)
		var v bool
		switch q {
		case "sub":
			v = ts.IsSubtypeOf(state, a, b)
		case "eq":
			v = ts.EqualTypes(state, a, b)
		default:
			v = ts.StrictEqualTypes(c, a, b)
		}
		return strconv.FormatBool(v), 0, nil
	case "cst", "intersect":
		types, err := s.types(p)
		if err != nil {
			return "", 0, err
		}
		if q == "cst" {
			return r(ts.CommonSuperType(c, types))
		}
		return r(c.IntersectTypes(types))
	case "capture":
		t, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		return opt(c.CaptureFromExpression(t))
	case "capture_subtyping":
		t, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		return opt(c.CaptureFromArguments(t, sema.CaptureForSubtyping))
	case "super", "subtype":
		conf, err := semaConf(p.word())
		if err != nil {
			return "", 0, err
		}
		t, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		a := ts.NewApproximator(c)
		if q == "super" {
			return opt(a.ApproximateToSuperType(t, conf))
		}
		return opt(a.ApproximateToSubType(t, conf))
	case "nullable":
		t, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		return strconv.FormatBool(c.CanBeNull(t, true)), 0, nil
	case "dnn":
		t, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		return r(c.MakeDefinitelyNotNullOrNotNull(t, false))
	case "withnull":
		t, err := s.ty(p)
		if err != nil {
			return "", 0, err
		}
		return r(c.WithNullability(t, p.word() == "true"))
	case "infer":
		rest := p.s[p.pos:]
		p.pos = len(p.s)
		text, err := s.infer(rest)
		return text, 0, err
	default:
		return "", 0, fmt.Errorf("unknown query %s", q)
	}
}

// debugSemaPanics re-raises panics of queries (debugging).
var debugSemaPanics = false

// catchQuery runs a query, turning a panic into ok false.
func (s *semaScript) catchQuery(p *semaParser) (text string, t sema.TypeId, err error, panicked bool) {
	defer func() {
		if r := recover(); r != nil {
			if debugSemaPanics {
				panic(r)
			}
			panicked = true
		}
	}()
	text, t, err = s.query(p)
	return
}

// RunSemaScript runs a type system script like `kestrel-oracle sema`.
func RunSemaScript(text string) (string, error) {
	var lines []string
	for l := range strings.SplitSeq(text, "\n") {
		if strings.TrimSpace(l) != "" && !strings.HasPrefix(l, "//") {
			lines = append(lines, l)
		}
	}
	s := &semaScript{env: ts.NewMapEnv(), params: map[string]sema.TypeParamId{}, vars: map[string]sema.TypeId{}}
	for _, l := range lines {
		p := &semaParser{s: l}
		if p.word() != "param" {
			continue
		}
		name := p.word()
		v := sema.Invariant
		switch p.word() {
		case "in":
			v = sema.In
		case "out":
			v = sema.Out
		}
		s.params[name] = sema.AllocTypeParam(sema.NewName(name), v, false)
	}
	for _, l := range lines {
		p := &semaParser{s: l}
		switch p.word() {
		case "class":
			id := sema.ParseClassId(p.word())
			k, err := semaKind(p.word())
			if err != nil {
				return "", err
			}
			m, err := semaModality(p.word())
			if err != nil {
				return "", err
			}
			var ps []sema.TypeParamId
			for !p.eat(':') {
				n := p.word()
				pid, ok := s.params[n]
				if !ok {
					return "", fmt.Errorf("unknown param %s", n)
				}
				ps = append(ps, pid)
			}
			supertypes, err := s.types(p)
			if err != nil {
				return "", err
			}
			s.env.AddClass(id, ts.ClassInfo{Like: sema.ClassLikeKind{Tag: sema.LikeClass, Class: k}, Status: sema.Status{Visibility: sema.Public, Modality: m}}, ps, supertypes)
		case "bounds":
			n := p.word()
			pid, ok := s.params[n]
			if !ok {
				return "", fmt.Errorf("unknown param %s", n)
			}
			p.eat(':')
			b, err := s.types(p)
			if err != nil {
				return "", err
			}
			if !pid.Data().Bounds.Set(b) {
				return "", fmt.Errorf("bounds of %s set twice", n)
			}
		case "language":
			v := p.word()
			var major, minor int
			if _, err := fmt.Sscanf(v, "%d.%d", &major, &minor); err != nil {
				return "", fmt.Errorf("bad language version %s", v)
			}
			version := ts.LanguageVersion{Major: uint8(major), Minor: uint8(minor)}
			s.env.Features = func(f ts.LanguageFeature) bool { return f.IsEnabledByDefault(version) }
		case "alias":
			id := sema.ParseClassId(p.word())
			p.eat('=')
			t, err := s.ty(p)
			if err != nil {
				return "", err
			}
			s.env.AddAlias(id, t)
		}
	}
	var out strings.Builder
	for _, l := range lines {
		p := &semaParser{s: l}
		switch p.word() {
		case "q":
			text, _, err, panicked := s.catchQuery(p)
			switch {
			case panicked:
				out.WriteString("panic")
			case err != nil:
				out.WriteString("error")
			default:
				out.WriteString(text)
			}
			out.WriteByte('\n')
		case "let":
			name := p.word()
			p.eat('=')
			if _, t, err, panicked := s.catchQuery(p); !panicked && err == nil && t != 0 {
				s.vars[name] = t
			}
		}
	}
	return out.String(), nil
}

func semaKind(s string) (sema.ClassKind, error) {
	switch s {
	case "class":
		return sema.KindClass, nil
	case "interface":
		return sema.KindInterface, nil
	case "enum":
		return sema.KindEnumClass, nil
	case "object":
		return sema.KindObject, nil
	case "annotation":
		return sema.KindAnnotationClass, nil
	}
	return 0, fmt.Errorf("unknown class kind %s", s)
}

func semaModality(s string) (sema.Modality, error) {
	switch s {
	case "final":
		return sema.Final, nil
	case "open":
		return sema.Open, nil
	case "abstract":
		return sema.Abstract, nil
	case "sealed":
		return sema.Sealed, nil
	}
	return 0, fmt.Errorf("unknown modality %s", s)
}
