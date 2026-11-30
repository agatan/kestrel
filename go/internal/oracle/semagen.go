package oracle

// Random type system scripts for TestSemaMatchesRust: a base hierarchy like the Rust type
// system tests', random user classes (variance, bounds including self types, generic
// supertypes), free type parameters, and random queries over random types.

import (
	"fmt"
	"math/rand/v2"
	"strings"
)

type semaGen struct {
	r       *rand.Rand
	b       strings.Builder
	classes []genClass // all classes, with their parameter count
	params  []string   // free type parameters
	vars    []string
	nParams int
}

type genClass struct {
	id         string
	arity      int
	interface_ bool
}

func (g *semaGen) line(format string, args ...any) {
	fmt.Fprintf(&g.b, format, args...)
	g.b.WriteByte('\n')
}

func (g *semaGen) param(variance string) string {
	g.nParams++
	name := fmt.Sprintf("P%d", g.nParams)
	g.line("param %s %s", name, variance)
	return name
}

func (g *semaGen) variance() string { return [...]string{"inv", "in", "out"}[g.r.IntN(3)] }

func (g *semaGen) base() {
	cls := func(id string, iface bool, arity int) { g.classes = append(g.classes, genClass{id, arity, iface}) }
	g.line("class kotlin/Any class open :")
	g.line("class kotlin/Nothing class final : kotlin/Any")
	g.line("class java/io/Serializable interface abstract : kotlin/Any")
	ct := g.param("in")
	g.line("class kotlin/Comparable interface abstract %s : kotlin/Any", ct)
	g.line("class kotlin/Number class abstract : kotlin/Any java/io/Serializable")
	g.line("class kotlin/CharSequence interface abstract : kotlin/Any")
	for _, n := range []string{"Int", "Long", "Short", "Byte"} {
		g.line("class kotlin/%s class final : kotlin/Number kotlin/Comparable<kotlin/%s> java/io/Serializable", n, n)
		cls("kotlin/"+n, false, 0)
	}
	g.line("class kotlin/String class final : kotlin/Comparable<kotlin/String> kotlin/CharSequence java/io/Serializable")
	it := g.param("out")
	g.line("class kotlin/collections/Iterable interface abstract %s : kotlin/Any", it)
	ce := g.param("out")
	g.line("class kotlin/collections/Collection interface abstract %s : kotlin/collections/Iterable<#%s>", ce, ce)
	le := g.param("out")
	g.line("class kotlin/collections/List interface abstract %s : kotlin/collections/Collection<#%s>", le, le)
	me := g.param("inv")
	g.line("class kotlin/collections/MutableList interface abstract %s : kotlin/collections/List<#%s>", me, me)
	ee := g.param("inv")
	g.line("bounds %s : kotlin/Enum<#%s>", ee, ee)
	g.line("class kotlin/Enum class abstract %s : kotlin/Any kotlin/Comparable<#%s>", ee, ee)
	g.line("class test/Color enum final : kotlin/Enum<test/Color>")
	g.line("class test/Size enum final : kotlin/Enum<test/Size>")
	g.line("alias test/Str = kotlin/String")
	for _, c := range []genClass{{"kotlin/Any", 0, false}, {"kotlin/Nothing", 0, false}, {"java/io/Serializable", 0, true},
		{"kotlin/Comparable", 1, true}, {"kotlin/Number", 0, false}, {"kotlin/CharSequence", 0, true}, {"kotlin/String", 0, false},
		{"kotlin/collections/Iterable", 1, true}, {"kotlin/collections/Collection", 1, true}, {"kotlin/collections/List", 1, true},
		{"kotlin/collections/MutableList", 1, true}, {"kotlin/Enum", 1, false}, {"test/Color", 0, false}, {"test/Size", 0, false},
		{"test/Str", 0, false}} {
		g.classes = append(g.classes, c)
	}
}

// userClasses adds random classes whose supertypes are earlier classes.
func (g *semaGen) userClasses(n int) {
	for i := range n {
		iface := g.r.IntN(2) == 0
		arity := g.r.IntN(3)
		var params []string
		for range arity {
			params = append(params, g.param(g.variance()))
		}
		id := fmt.Sprintf("test/C%d", i)
		// Bounds: none, another type, or a self type (C<P> where P : C<P>).
		for _, p := range params {
			switch g.r.IntN(4) {
			case 0:
				g.line("bounds %s : %s", p, g.denotable(1, params))
			case 1:
				if arity == 1 {
					g.line("bounds %s : %s<#%s>", p, id, p)
				}
			}
		}
		var supers []string
		if !iface {
			// one superclass
			var cands []genClass
			for _, c := range g.classes {
				if !c.interface_ && c.id != "kotlin/Nothing" && !strings.HasPrefix(c.id, "kotlin/Int") && c.id != "test/Str" {
					cands = append(cands, c)
				}
			}
			supers = append(supers, g.superInstance(cands[g.r.IntN(len(cands))], params))
		}
		for range g.r.IntN(3) {
			var cands []genClass
			for _, c := range g.classes {
				if c.interface_ {
					cands = append(cands, c)
				}
			}
			supers = append(supers, g.superInstance(cands[g.r.IntN(len(cands))], params))
		}
		if len(supers) == 0 {
			supers = []string{"kotlin/Any"}
		}
		kind, modality := "class", [...]string{"final", "open", "abstract"}[g.r.IntN(3)]
		if iface {
			kind, modality = "interface", "abstract"
		}
		g.line("class %s %s %s %s : %s", id, kind, modality, strings.Join(params, " "), strings.Join(supers, " "))
		g.classes = append(g.classes, genClass{id, arity, iface})
	}
}

// superInstance is a supertype of a declaration: invariant, denotable arguments (kotlinc
// rejects projections and non-denotable types there).
func (g *semaGen) superInstance(c genClass, params []string) string {
	if c.arity == 0 {
		return c.id
	}
	args := make([]string, c.arity)
	for i := range args {
		args[i] = g.denotable(2, params)
	}
	return c.id + "<" + strings.Join(args, ", ") + ">"
}

// denotable is a class or type parameter type with invariant or projected denotable
// arguments (no flexible, definitely-not-null, integer literal or captured types).
func (g *semaGen) denotable(depth int, params []string) string {
	q := ""
	if g.r.IntN(5) == 0 {
		q = "?"
	}
	if len(params) > 0 && g.r.IntN(3) == 0 {
		return "#" + params[g.r.IntN(len(params))] + q
	}
	if depth >= 3 {
		return [...]string{"kotlin/Int", "kotlin/String", "kotlin/Any", "kotlin/Number"}[g.r.IntN(4)] + q
	}
	c := g.classes[g.r.IntN(len(g.classes))]
	if c.arity == 0 {
		return c.id + q
	}
	args := make([]string, c.arity)
	for i := range args {
		switch g.r.IntN(6) {
		case 0:
			args[i] = "*"
		case 1:
			args[i] = "out " + g.denotable(depth+1, params)
		case 2:
			args[i] = "in " + g.denotable(depth+1, params)
		default:
			args[i] = g.denotable(depth+1, params)
		}
	}
	return c.id + "<" + strings.Join(args, ", ") + ">" + q
}

// instance is a type of class c with random arguments (over the given parameters).
func (g *semaGen) instance(c genClass, depth int, params []string) string {
	if c.arity == 0 {
		return c.id
	}
	args := make([]string, c.arity)
	for i := range args {
		args[i] = g.arg(depth, params)
	}
	return c.id + "<" + strings.Join(args, ", ") + ">"
}

func (g *semaGen) arg(depth int, params []string) string {
	switch g.r.IntN(8) {
	case 0:
		return "*"
	case 1:
		return "in " + g.typ(depth+1, params)
	case 2:
		return "out " + g.typ(depth+1, params)
	}
	return g.typ(depth+1, params)
}

// typ is a random type; params are the type parameters in scope (and the free ones).
func (g *semaGen) typ(depth int, params []string) string {
	all := append(append([]string(nil), params...), g.params...)
	q := ""
	if g.r.IntN(5) == 0 {
		q = "?"
	}
	switch k := g.r.IntN(14); {
	case k < 2 && len(all) > 0:
		return "#" + all[g.r.IntN(len(all))] + q
	case k == 2 && len(g.vars) > 0:
		v := g.vars[g.r.IntN(len(g.vars))]
		if g.r.IntN(2) == 0 {
			return "$" + v + "[0]"
		}
		return "$" + v
	case k == 3 && depth < 3:
		// flexible: trivial or (Mutable)List-like
		l := g.instance(g.classes[g.r.IntN(len(g.classes))], depth+1, params)
		if g.r.IntN(2) == 0 {
			return "ft(" + l + ", " + l + "?)"
		}
		return "ft(" + l + ", kotlin/Any?)"
	case k == 4 && len(all) > 0:
		return "dnn(#" + all[g.r.IntN(len(all))] + ")"
	case k == 5:
		return fmt.Sprintf("ilt(%d)", [...]int64{1, 200, 40000, 3000000000, -5}[g.r.IntN(5)])
	}
	if depth >= 3 {
		return [...]string{"kotlin/Int", "kotlin/String", "kotlin/Any", "kotlin/Number"}[g.r.IntN(4)] + q
	}
	return g.instance(g.classes[g.r.IntN(len(g.classes))], depth, params) + q
}

// projected is a generic class type with at least one projected argument (something to
// capture).
func (g *semaGen) projected() string {
	var generic []genClass
	for _, c := range g.classes {
		if c.arity > 0 {
			generic = append(generic, c)
		}
	}
	c := generic[g.r.IntN(len(generic))]
	args := make([]string, c.arity)
	for i := range args {
		args[i] = g.arg(1, nil)
	}
	args[g.r.IntN(len(args))] = [...]string{"*", "in " + g.typ(1, nil), "out " + g.typ(1, nil)}[g.r.IntN(3)]
	q := ""
	if g.r.IntN(5) == 0 {
		q = "?"
	}
	return c.id + "<" + strings.Join(args, ", ") + ">" + q
}

var semaConfs = []string{"local", "public_save", "public_anon", "public_local_anon", "incorporation", "stub_incorporation",
	"subtype_captured", "internal", "final", "intermediate", "type_argument", "backend"}

func (g *semaGen) queries(n int) {
	t := func() string { return g.typ(0, nil) }
	for i := range n {
		switch g.r.IntN(13) {
		case 0, 1:
			g.line("q sub %s %s", t(), t())
		case 2:
			g.line("q eq %s %s", t(), t())
		case 3:
			g.line("q strict %s %s", t(), t())
		case 4:
			types := make([]string, 2+g.r.IntN(2))
			for j := range types {
				types[j] = t()
			}
			g.line("q cst %s", strings.Join(types, " "))
		case 5:
			g.line("q intersect %s %s", t(), t())
		case 6, 7:
			v := fmt.Sprintf("v%d", i)
			op := "capture"
			if g.r.IntN(3) == 0 {
				op = "capture_subtyping"
			}
			g.line("let %s = %s %s", v, op, g.projected())
			g.vars = append(g.vars, v)
		case 8, 9:
			dir := "super"
			if g.r.IntN(3) == 0 {
				dir = "subtype"
			}
			g.line("q %s %s %s", dir, semaConfs[g.r.IntN(len(semaConfs))], t())
		case 10:
			g.line("q nullable %s", t())
		case 11:
			g.line("q dnn %s", t())
		default:
			g.line("q withnull %s %v", t(), g.r.IntN(2) == 0)
		}
	}
}

// GenerateSemaScript is a random type system script (seeded).
func GenerateSemaScript(seed uint64, classes, queries int) string {
	g := &semaGen{r: rand.New(rand.NewPCG(seed, 0x5e3a))}
	g.base()
	for range 2 {
		p := g.param(g.variance())
		if g.r.IntN(2) == 0 {
			g.line("bounds %s : %s", p, [...]string{"kotlin/Number", "kotlin/CharSequence", "kotlin/Any", "kotlin/Comparable<#" + p + ">"}[g.r.IntN(4)])
		}
		g.params = append(g.params, p)
	}
	g.userClasses(classes)
	g.queries(queries)
	return g.b.String()
}
