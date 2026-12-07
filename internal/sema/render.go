package sema

// Type rendering (ConeTypeRendererForReadability-like with fully qualified class names; port
// of crates/kestrel_sema/src/render.rs).

import (
	"strconv"
	"strings"

	"github.com/agatan/kestrel/internal/rsdebug"
)

func RenderType(t TypeId) string {
	var b strings.Builder
	renderInto(t, &b)
	return b.String()
}

func renderInto(t TypeId, b *strings.Builder) {
	d := t.Value()
	q := func(nullable bool) {
		if nullable {
			b.WriteByte('?')
		}
	}
	switch d.Kind {
	case KClass:
		b.WriteString(d.Class.FqName().String())
		if len(d.Args()) > 0 {
			b.WriteByte('<')
			for i, a := range d.Args() {
				if i > 0 {
					b.WriteString(", ")
				}
				renderProjection(a, b)
			}
			b.WriteByte('>')
		}
		q(d.Nullable)
	case KTypeParameter:
		b.WriteString(d.Param.Name().String())
		q(d.Nullable)
	case KFlexible:
		b.WriteString("ft<")
		renderInto(d.Lower, b)
		b.WriteString(", ")
		renderInto(d.Upper, b)
		b.WriteByte('>')
	case KDefinitelyNotNull:
		renderInto(d.Lower, b)
		b.WriteString(" & Any")
	case KIntersection:
		b.WriteString("it(")
		for i, x := range d.Types() {
			if i > 0 {
				b.WriteString(" & ")
			}
			renderInto(x, b)
		}
		b.WriteByte(')')
	case KCaptured:
		b.WriteString("CapturedType(")
		renderProjection(d.Constructor.Data().Projection, b)
		b.WriteByte(')')
		q(d.Nullable)
	case KTypeVariable:
		b.WriteString("TypeVariable(" + strconv.FormatUint(uint64(d.Var), 10) + ")")
		q(d.Nullable)
	case KStub:
		b.WriteString("Stub(" + strconv.FormatUint(uint64(d.Var), 10) + ")")
		q(d.Nullable)
	case KIntegerLiteral:
		b.WriteString("ILT: " + strconv.FormatInt(d.Lit.Value, 10))
		q(d.Nullable)
	case KError:
		b.WriteString("ERROR CLASS: ")
		b.WriteString(d.Error().debug())
	case KDynamic:
		b.WriteString("dynamic")
	}
}

func renderProjection(p Projection, b *strings.Builder) {
	switch p.Kind {
	case ProjStar:
		b.WriteByte('*')
	case ProjInvariant, ProjConflicting:
		renderInto(p.Type, b)
	case ProjIn:
		b.WriteString("in ")
		renderInto(p.Type, b)
	case ProjOut:
		b.WriteString("out ")
		renderInto(p.Type, b)
	}
}

// debug is Rust's {:?} of ErrorKind.
func (e *ErrorKind) debug() string {
	quote := func(s string) string { return string(rsdebug.AppendQuoted(nil, s)) }
	opt := func(set bool, v string) string {
		if !set {
			return "None"
		}
		return "Some(" + v + ")"
	}
	param := func(p TypeParamId) string { return "TypeParamId(" + strconv.FormatUint(uint64(p), 10) + ")" }
	switch e.Tag {
	case ErrUnresolvedType:
		return "UnresolvedType(" + quote(e.Text) + ")"
	case ErrUnresolvedQualifier:
		return "UnresolvedQualifier(" + quote(e.Text) + ")"
	case ErrUninferred:
		return "Uninferred(" + opt(e.Param != 0, param(e.Param)) + ")"
	case ErrCannotInferTypeParameterType:
		return "CannotInferTypeParameterType { parameter: " + param(e.Param) + ", reason: " + quote(e.Text) + " }"
	case ErrRecursionInImplicitTypes:
		return "RecursionInImplicitTypes"
	case ErrCannotInferValueParameterType:
		name := ""
		if e.Name != 0 {
			name = e.Name.String()
		}
		return "CannotInferValueParameterType { parameter: " + opt(e.Name != 0, name) + ", top_level_lambda: " + strconv.FormatBool(e.TopLevelLambda) + " }"
	case ErrCannotBeResolved:
		return "CannotBeResolved(" + quote(e.Text) + ")"
	}
	return "Other(" + quote(e.Text) + ")"
}
