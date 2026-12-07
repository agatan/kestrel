package harness

// The `infer` query of type system scripts (crates/kestrel_oracle/src/sema_script.rs documents
// it): a call-like constraint system completed in FULL mode.

import (
	"fmt"
	"strings"

	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/sema"
	ts "github.com/agatan/kestrel/internal/sema/typesystem"
)

// scriptLambda is `lambda E I O B`: a resolved lambda (expected type E, input I, output O)
// whose body has type B.
type scriptLambda struct {
	expected, output, body sema.TypeId
	inputs                 []sema.TypeId
	analyzed               bool
}

func (l *scriptLambda) ExpectedType() sema.TypeId { return l.expected }
func (l *scriptLambda) Analyzed() bool            { return l.analyzed }
func (l *scriptLambda) Kind() inference.AtomKind  { return inference.AtomResolvedLambda }
func (l *scriptLambda) InputTypes() []sema.TypeId { return l.inputs }
func (l *scriptLambda) OutputType() sema.TypeId   { return l.output }

// scriptTvLambda is `tvlambda E N B`: a lambda with N parameters without declared types, a
// type variable E as expected type and body type B.
type scriptTvLambda struct {
	expected, body, revised sema.TypeId
	parameters              int
	declared                []sema.TypeId
	hasDeclared             bool
	registered              []sema.TypeVarId
	analyzed                bool
}

func (l *scriptTvLambda) ExpectedType() sema.TypeId { return l.expected }
func (l *scriptTvLambda) Analyzed() bool            { return l.analyzed }
func (l *scriptTvLambda) Kind() inference.AtomKind {
	return inference.AtomLambdaWithTypeVariableAsExpectedType
}
func (l *scriptTvLambda) InputTypes() []sema.TypeId                 { return []sema.TypeId{l.expected} }
func (l *scriptTvLambda) OutputType() sema.TypeId                   { return 0 }
func (l *scriptTvLambda) RevisedExpectedType() sema.TypeId          { return l.revised }
func (l *scriptTvLambda) ReviseExpectedType(t sema.TypeId)          { l.revised = t }
func (l *scriptTvLambda) RegisteredTypeVariables() []sema.TypeVarId { return l.registered }
func (l *scriptTvLambda) AddRegisteredTypeVariables(vs []sema.TypeVarId) {
	l.registered = append(l.registered, vs...)
}
func (l *scriptTvLambda) NeedsResolution() bool { return false }
func (l *scriptTvLambda) CreateArgumentConstraintPosition() inference.ConstraintPosition {
	return inference.ArgumentPosition(3)
}
func (l *scriptTvLambda) IsFunctionExpression() bool                     { return false }
func (l *scriptTvLambda) IsFunctionExpressionWithReceiver() bool         { return false }
func (l *scriptTvLambda) ContextParameterCountOfFunctionExpression() int { return 0 }
func (l *scriptTvLambda) IsLambda() bool                                 { return true }
func (l *scriptTvLambda) IsSuspend() bool                                { return false }
func (l *scriptTvLambda) ParameterTypesFromDeclaration() ([]sema.TypeId, bool) {
	return l.declared, l.hasDeclared
}
func (l *scriptTvLambda) UpdateParameterTypesFromDeclaration(types []sema.TypeId, ok bool) {
	l.declared, l.hasDeclared = types, ok
}
func (l *scriptTvLambda) ExtractLambdaParameterTypesFromDeclaration() ([]sema.TypeId, bool) {
	if l.parameters == 0 {
		return nil, false
	}
	return make([]sema.TypeId, l.parameters), true
}

// scriptHost is the completion host of `infer`: the call's variables and its lambdas.
type scriptHost struct {
	vars  []sema.TypeVarId
	atoms []inference.PostponedAtom
	log   []string
}

func (h *scriptHost) OrderedNotAnalyzedPostponedArguments() []inference.PostponedAtom {
	var out []inference.PostponedAtom
	for _, a := range h.atoms {
		if !a.Analyzed() {
			out = append(out, a)
		}
	}
	return out
}
func (h *scriptHost) OrderedTypeVariables() []sema.TypeVarId {
	v := append([]sema.TypeVarId(nil), h.vars...)
	for _, a := range h.atoms {
		if l, ok := a.(*scriptTvLambda); ok {
			v = append(v, l.registered...)
		}
	}
	return v
}
func (h *scriptHost) FindStatementOfFirstAtomWithVariable(sema.TypeVarId) (inference.ElementRef, bool) {
	return 100, true
}
func (h *scriptHost) FirstTopLevelAtomExpression() (inference.ElementRef, bool) { return 100, true }
func (h *scriptHost) Analyze(s *inference.System, atom inference.PostponedAtom, withPCLASession bool) {
	switch l := atom.(type) {
	case *scriptLambda:
		sub := s.BuildCurrentSubstitutor()
		inputs := make([]string, len(l.inputs))
		for i, t := range l.inputs {
			inputs[i] = sema.RenderType(ts.SubstituteOrSelf(sub, s.Ctx(), t))
		}
		pcla := ""
		if withPCLASession {
			pcla = "PCLA"
		}
		h.log = append(h.log, "analyze"+pcla+"("+strings.Join(inputs, ", ")+")")
		// The return type with the fixed variables substituted, as body resolution sees it.
		s.AddSubtypeConstraint(l.body, ts.SubstituteOrSelf(sub, s.Ctx(), l.output), inference.ConstraintPosition{Kind: inference.PosLambdaArgument, Element: 1, ReturnExpression: 2, HasReturnExpression: true})
		l.analyzed = true
	case *scriptTvLambda:
		h.log = append(h.log, "analyzeTv")
		l.analyzed = true
	}
}
func (h *scriptHost) AnalyzeContextSensitiveAlternative(*inference.System, inference.PostponedAtom) {
	panic("oracle: unexpected context-sensitive alternative")
}
func (h *scriptHost) AnalyzeStaticReceiverState(*inference.System, inference.StaticReceiverState) {
	panic("oracle: unexpected static receiver state")
}
func (h *scriptHost) FindFirstAtomWithExpectedTypeAsStaticReceiverForFixation(*inference.System, []inference.PostponedAtom,
	*inference.DependencyProvider) (inference.StaticReceiverState, bool, bool) {
	return nil, false, false
}
func (h *scriptHost) TransformToResolvedLambda(_ *inference.System, atom inference.PostponedAtom, revised sema.TypeId) {
	l := atom.(*scriptTvLambda)
	h.log = append(h.log, "transform("+sema.RenderType(revised)+")")
	var args []sema.TypeId
	for _, a := range revised.TypeArguments() {
		if t, ok := a.TypeOrNone(); ok {
			args = append(args, t)
		}
	}
	resolved := &scriptLambda{expected: revised, inputs: args[:len(args)-1], output: args[len(args)-1], body: l.body}
	for i, a := range h.atoms {
		if a == atom {
			h.atoms[i] = resolved
		}
	}
}
func (h *scriptHost) IsIDEMode() bool { return false }

func (s *semaScript) infer(text string) (string, error) {
	parts := strings.Split(text, ";")
	var params []sema.TypeParamId
	for _, n := range strings.Fields(parts[0]) {
		p, ok := s.params[n]
		if !ok {
			return "", fmt.Errorf("unknown param %s", n)
		}
		params = append(params, p)
	}
	c := ts.NewContext(s.env)
	components := inference.NewComponents(c, ts.NewApproximator(c))
	sys := components.NewSystem(&inference.Arena{})
	vars := make([]sema.TypeVarId, len(params))
	m := make([]ts.ParamSubstitution, len(params))
	for i, p := range params {
		vars[i] = inference.NewTypeParameterBasedTypeVariable(p)
		m[i] = ts.ParamSubstitution{Param: p, Type: c.TypeVariableDefaultType(vars[i])}
	}
	sub := ts.CreateSubstitutorByMap(m, false)
	subst := func(t sema.TypeId) sema.TypeId {
		if sub == nil {
			return t
		}
		return ts.SubstituteOrSelf(sub, c, t)
	}
	for _, v := range vars {
		sys.RegisterVariable(v)
	}
	for i, p := range params {
		for _, b := range c.GetUpperBounds(p) {
			sys.AddSubtypeConstraint(c.TypeVariableDefaultType(vars[i]), subst(b), inference.Position(inference.PosDeclaredUpperBound))
		}
	}
	var ret sema.TypeId
	n := 0
	host := &scriptHost{vars: vars}
	for _, part := range parts[1:] {
		q := &semaParser{s: part}
		op := q.word()
		a0, err := s.ty(q)
		if err != nil {
			return "", err
		}
		a := subst(a0)
		switch op {
		case "ret":
			ret = a
		case "lambda":
			var ts3 [3]sema.TypeId
			for i := range ts3 {
				t, err := s.ty(q)
				if err != nil {
					return "", err
				}
				ts3[i] = subst(t)
			}
			host.atoms = append(host.atoms, &scriptLambda{expected: a, inputs: []sema.TypeId{ts3[0]}, output: ts3[1], body: ts3[2]})
		case "tvlambda":
			var parameters int
			if _, err := fmt.Sscan(q.word(), &parameters); err != nil {
				return "", err
			}
			body, err := s.ty(q)
			if err != nil {
				return "", err
			}
			host.atoms = append(host.atoms, &scriptTvLambda{expected: a, parameters: parameters, body: subst(body)})
		case "sub", "eq", "recv", "expect":
			b0, err := s.ty(q)
			if err != nil {
				return "", err
			}
			b := subst(b0)
			position := inference.ArgumentPosition(inference.ElementRef(n))
			switch op {
			case "recv":
				position = inference.ConstraintPosition{Kind: inference.PosReceiver, Element: inference.ElementRef(n)}
			case "expect":
				position = inference.Position(inference.PosExpectedType)
			}
			n++
			if op == "eq" {
				sys.AddEqualityConstraint(a, b, position)
			} else {
				sys.AddSubtypeConstraint(a, b, position)
			}
		default:
			return "", fmt.Errorf("unknown inference operation %s", op)
		}
	}
	if ret == 0 {
		return "", fmt.Errorf("no ret")
	}
	sys.AsConstraintSystemCompleterContext()
	sys.Complete(inference.CompletionFull, ret, host, false)
	name := func(v sema.TypeVarId) string { return v.Data().DebugName.String() }
	fixed := make([]string, len(vars))
	for i, v := range vars {
		if t, ok := sys.FixedTypeVariables().Get(v); ok {
			fixed[i] = name(v) + "=" + sema.RenderType(t)
		} else {
			fixed[i] = name(v) + "=-"
		}
	}
	r := sema.RenderType
	errors := make([]string, len(sys.Errors()))
	for i, e := range sys.Errors() {
		switch e.Kind {
		case inference.ErrNewConstraintError:
			errors[i] = fmt.Sprintf("NewConstraintError(%s, %s)", r(e.LowerType), r(e.UpperType))
		case inference.ErrNewConstraintWarning:
			errors[i] = fmt.Sprintf("NewConstraintWarning(%s, %s)", r(e.LowerType), r(e.UpperType))
		case inference.ErrCapturedTypeFromSubtyping:
			errors[i] = fmt.Sprintf("CapturedTypeFromSubtyping(%s, %s)", name(e.TypeVariable), r(e.ConstraintType))
		case inference.ErrNotEnoughInformationForTypeParameter:
			errors[i] = fmt.Sprintf("NotEnoughInformation(%s)", name(e.TypeVariable))
		case inference.ErrInferredIntoDeclaredUpperBounds:
			errors[i] = fmt.Sprintf("InferredIntoDeclaredUpperBounds(%s)", name(e.TypeVariable))
		case inference.ErrConstrainingTypeIsError:
			errors[i] = fmt.Sprintf("ConstrainingTypeIsError(%s, %s)", name(e.TypeVariable), r(e.ConstraintType))
		case inference.ErrInferredEmptyIntersection:
			types := make([]string, len(e.IncompatibleTypes))
			for j, t := range e.IncompatibleTypes {
				types[j] = r(t)
			}
			errors[i] = fmt.Sprintf("InferredEmptyIntersection(%s, %v, [%s])", name(e.TypeVariable), e.IsError, strings.Join(types, ", "))
		case inference.ErrOnlyInputTypesDiagnostic:
			errors[i] = fmt.Sprintf("OnlyInputTypes(%s)", name(e.TypeVariable))
		default:
			errors[i] = "MultiLambdaBuilderInferenceRestriction"
		}
	}
	out := fmt.Sprintf("%s | %s | contradiction=%v", strings.Join(fixed, " "), strings.Join(errors, ", "), sys.HasContradiction())
	if len(host.log) != 0 {
		out += " | " + strings.Join(host.log, ", ")
	}
	return out, nil
}
