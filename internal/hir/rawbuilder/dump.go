package rawbuilder

// Port of crates/kestrel_hir_builder/src/dump.rs: a compact textual dump of a hir.File (in the
// spirit of FIR's FirRenderer), for tests, debugging and the differential oracle.
//
// Expressions are printed Kotlin-like with the desugarings made explicit: R|x| is a reference
// resolved by the raw builder, D|p| a delegate field reference, `a?.{ $subj$.b }` a safe call,
// `when (...) { ... }` covers if, `^f expr` is a return to f, `break@<loop#n>` names the loop
// expression. With sources, every node is followed by the CST node text of its source (and
// the KtFakeSourceElementKind of synthetic nodes).

import (
	"fmt"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/rsdebug"
	"github.com/agatan/kestrel/internal/sema"
	"github.com/agatan/kestrel/internal/syntax"
)

// Dump dumps the file without sources.
func Dump(f *hir.File) string { return (&dumper{file: f}).run() }

// DumpWithSources dumps the file with the source text/kind of every node.
func DumpWithSources(f *hir.File, t *syntax.Tree) string { return (&dumper{file: f, tree: t}).run() }

type arenaView struct {
	a    *hir.Body
	body sema.BodyId
}

type dumper struct {
	file   *hir.File
	tree   *syntax.Tree
	out    strings.Builder
	indent int
}

func (d *dumper) fileArena() arenaView               { return arenaView{a: &d.file.Arena} }
func (d *dumper) bodyArena(id sema.BodyId) arenaView { return arenaView{a: d.file.Body(id), body: id} }

func (d *dumper) run() string {
	fa := d.fileArena()
	fmt.Fprintf(&d.out, "FILE package %s\n", d.file.Package)
	for _, i := range d.file.Imports {
		fq := "<error>"
		if i.FqName != 0 {
			fq = i.FqName.String()
		}
		d.out.WriteString("import " + fq)
		if i.IsAllUnder {
			d.out.WriteString(".*")
		}
		if i.Alias != 0 {
			d.out.WriteString(" as " + i.Alias.String())
		}
		d.out.WriteByte('\n')
	}
	for _, a := range d.file.FileAnnotations {
		d.out.WriteString(d.expr(fa, a))
		d.out.WriteByte('\n')
	}
	for _, x := range d.file.Declarations {
		d.decl(fa, x)
	}
	return d.out.String()
}

func (d *dumper) line(s string) {
	for range d.indent {
		d.out.WriteString("  ")
	}
	d.out.WriteString(s)
	d.out.WriteByte('\n')
}

func (d *dumper) src(s hir.Source) string {
	var out strings.Builder
	if s.Kind == sema.SrcDesugared {
		out.WriteString(" {" + s.D.String() + "}")
	}
	if d.tree != nil && !s.Src.IsNone() && int(s.Src) < d.tree.Len() {
		text := d.tree.Str(syntax.NodeID(s.Src))
		out.WriteString(" `")
		n := 0
		for _, c := range text {
			if n == 40 {
				break
			}
			if c == '\n' {
				c = ' '
			}
			out.WriteRune(c)
			n++
		}
		out.WriteByte('`')
	}
	return out.String()
}

func mods(m hir.Modifiers) string {
	names := m.Names()
	if len(names) == 0 {
		return ""
	}
	return strings.ToLower(strings.Join(names, " ")) + " "
}

func (d *dumper) codeExpr(c hir.Code) string { return d.expr(d.bodyArena(c.Body), c.Root) }

func (d *dumper) annotations(a arenaView, ids []sema.ExprId) string {
	var s strings.Builder
	for _, id := range ids {
		s.WriteString(d.expr(a, id))
		s.WriteByte(' ')
	}
	return s.String()
}

// ---------------------------------------------------------------------------- declarations

func (d *dumper) decl(a arenaView, id sema.DeclId) {
	x := a.a.Decl(id)
	anns := d.annotations(a, x.Annotations)
	ms := mods(x.Modifiers)
	origin := ""
	if x.Origin != hir.OriginSource {
		origin = "[" + x.Origin.String() + "] "
	}
	src := d.src(x.Source)
	head := origin + anns + ms
	switch k := x.Kind.(type) {
	case *hir.ClassDecl:
		kw := "class"
		if k.IsAnonymousObject {
			kw = "object"
		}
		tps := d.typeParams(a, k.TypeParameters)
		var supers []string
		for _, s := range k.SuperTypes {
			supers = append(supers, d.typeRef(a, s))
		}
		local := ""
		if k.IsLocal {
			local = "local"
		}
		d.line(fmt.Sprintf("%s%s:%s %s%s : %s %s%s {", head, kw, classKindName(k.ClassKind), k.ClassId, tps, strings.Join(supers, ", "), local, src))
		d.indent++
		for _, m := range k.Declarations {
			d.decl(a, m)
		}
		d.indent--
		d.line("}")
	case *hir.TypeAliasDecl:
		tps := d.typeParams(a, k.TypeParameters)
		e := d.typeRef(a, k.Expanded)
		d.line(fmt.Sprintf("%stypealias %s%s = %s%s", head, x.Name, tps, e, src))
	case *hir.FunctionDecl:
		tps := d.typeParams(a, k.TypeParameters)
		recv := ""
		if k.Receiver != nil {
			recv = d.typeRef(a, k.Receiver.TypeRef) + "."
		}
		params := d.params(a, k.ValueParameters)
		ctx := d.context(a, k.ContextParameters)
		ret := d.typeRef(a, k.ReturnType)
		contract := d.contract(k.Contract)
		d.bodyLine(fmt.Sprintf("%s%sfun %s%s%s(%s): %s%s%s", head, ctx, tps, recv, x.Name, params, ret, contract, src), k.Body)
	case *hir.ConstructorDecl:
		params := d.params(a, k.ValueParameters)
		ret := d.typeRef(a, k.ReturnType)
		deleg := ""
		if k.DelegatedCall != nil {
			deleg = " : " + d.codeExpr(*k.DelegatedCall)
		}
		kind := "constructor"
		if k.IsError {
			kind = "error-constructor"
		} else if k.IsPrimary {
			kind = "primary-constructor"
		}
		d.bodyLine(fmt.Sprintf("%s%s(%s): %s%s%s", head, kind, params, ret, deleg, src), k.Body)
	case *hir.PropertyDecl:
		kw := "val"
		if k.IsVar {
			kw = "var"
		}
		recv := ""
		if k.Receiver != nil {
			recv = d.typeRef(a, k.Receiver.TypeRef) + "."
		}
		tps := d.typeParams(a, k.TypeParameters)
		ty := d.typeRef(a, k.ReturnType)
		var flags []string
		if k.IsLocal {
			flags = append(flags, "local")
		}
		if k.IsDestructuringContainer {
			flags = append(flags, "destructuring-container")
		}
		if k.IsCatchParameter {
			flags = append(flags, "catch-parameter")
		}
		if k.IsForLoopParameter {
			flags = append(flags, "for-loop-parameter")
		}
		if k.FromParameter != 0 {
			flags = append(flags, "from-parameter")
		}
		fl := ""
		if len(flags) > 0 {
			fl = " [" + strings.Join(flags, ",") + "]"
		}
		init := ""
		if k.Initializer != nil {
			init = " = " + d.codeExpr(*k.Initializer)
		}
		delegate := ""
		if k.Delegate != nil {
			delegate = " by " + d.codeExpr(*k.Delegate)
		}
		var accessors []sema.DeclId
		for _, y := range []sema.DeclId{k.Getter, k.Setter, k.BackingField} {
			if y != 0 {
				accessors = append(accessors, y)
			}
		}
		show := false
		for _, y := range accessors {
			switch acc := a.a.Decl(y).Kind.(type) {
			case *hir.AccessorDecl:
				if !acc.IsDefault || len(a.a.Decl(y).Annotations) > 0 {
					show = true
				}
			case *hir.BackingFieldDecl:
				if !acc.IsDefault {
					show = true
				}
			}
		}
		d.line(fmt.Sprintf("%s%s %s%s%s: %s%s%s%s%s", head, kw, tps, recv, x.Name, ty, init, delegate, fl, src))
		if show {
			d.indent++
			for _, y := range accessors {
				d.decl(a, y)
			}
			d.indent--
		}
	case *hir.AccessorDecl:
		params := d.params(a, k.ValueParameters)
		ret := d.typeRef(a, k.ReturnType)
		kw := "set"
		if k.IsGetter {
			kw = "get"
		}
		def := ""
		if k.IsDefault {
			def = " [default]"
		}
		d.bodyLine(fmt.Sprintf("%s%s(%s): %s%s%s", head, kw, params, ret, def, src), k.Body)
	case *hir.BackingFieldDecl:
		ty := d.typeRef(a, k.TypeRef)
		init := ""
		if k.Initializer != nil {
			init = " = " + d.codeExpr(*k.Initializer)
		}
		d.line(fmt.Sprintf("%sfield: %s%s%s", head, ty, init, src))
	case *hir.FieldDecl:
		ty := d.typeRef(a, k.TypeRef)
		init := d.codeExpr(k.Initializer)
		d.line(fmt.Sprintf("%sfield %s: %s = %s%s", head, x.Name, ty, init, src))
	case *hir.ValueParameterDecl:
		d.line(d.param(a, id) + src)
	case *hir.TypeParameterDecl:
		d.line(d.typeParams(a, []sema.DeclId{id}) + src)
	case *hir.EnumEntryDecl:
		d.line(fmt.Sprintf("%senum entry %s%s", head, x.Name, src))
		if k.Initializer != nil {
			s := d.codeExpr(*k.Initializer)
			d.indent++
			d.line("= " + s)
			d.indent--
		}
	case *hir.AnonymousInitializerDecl:
		d.bodyLine(head+"init"+src, k.Body)
	case *hir.AnonymousFunctionDecl:
		d.line(d.anonymousFunction(a, id))
	case *hir.DanglingModifierListDecl:
		d.line(head + "<dangling modifier list>" + src)
	}
}

var classKindNames = [...]string{"Class", "Interface", "EnumClass", "EnumEntry", "AnnotationClass", "Object"}

func classKindName(k sema.ClassKind) string { return classKindNames[k] }

func (d *dumper) bodyLine(head string, body *hir.Code) {
	if body == nil {
		d.line(head)
		return
	}
	s := d.codeExpr(*body)
	lines := rustLines(s)
	first := ""
	if len(lines) > 0 {
		first = lines[0]
	}
	d.line(head + " " + first)
	for _, l := range lines[min(1, len(lines)):] {
		d.line(l)
	}
}

// rustLines is str::lines (no trailing empty line; `\r\n` endings stripped).
func rustLines(s string) []string {
	if s == "" {
		return nil
	}
	parts := strings.Split(s, "\n")
	if parts[len(parts)-1] == "" {
		parts = parts[:len(parts)-1]
	}
	for i, p := range parts {
		parts[i] = strings.TrimSuffix(p, "\r")
	}
	return parts
}

func (d *dumper) contract(c *hir.ContractDescription) string {
	switch {
	case c == nil:
		return ""
	case !c.IsLegacy:
		var e []string
		for _, x := range c.Effects {
			e = append(e, d.codeExpr(x))
		}
		return " contract [" + strings.Join(e, ", ") + "]"
	}
	diag := ""
	if c.HasDiagnostic {
		diag = " " + c.Diagnostic.String()
	}
	return " contract <legacy" + diag + ">"
}

func (d *dumper) typeParams(a arenaView, ids []sema.DeclId) string {
	if len(ids) == 0 {
		return ""
	}
	var parts []string
	for _, id := range ids {
		x := a.a.Decl(id)
		tp, ok := x.Kind.(*hir.TypeParameterDecl)
		if !ok {
			continue
		}
		var bounds []string
		for _, bd := range tp.Bounds {
			bounds = append(bounds, d.typeRef(a, bd))
		}
		v := ""
		switch tp.Variance {
		case sema.In:
			v = "in "
		case sema.Out:
			v = "out "
		}
		r := ""
		if tp.IsReified {
			r = "reified "
		}
		parts = append(parts, fmt.Sprintf("%s%s%s : %s", r, v, x.Name, strings.Join(bounds, " & ")))
	}
	return "<" + strings.Join(parts, ", ") + "> "
}

func (d *dumper) params(a arenaView, ids []sema.DeclId) string {
	parts := make([]string, len(ids))
	for i, p := range ids {
		parts[i] = d.param(a, p)
	}
	return strings.Join(parts, ", ")
}

func (d *dumper) context(a arenaView, ids []sema.DeclId) string {
	if len(ids) == 0 {
		return ""
	}
	return "context(" + d.params(a, ids) + ") "
}

func (d *dumper) param(a arenaView, id sema.DeclId) string {
	x := a.a.Decl(id)
	p, ok := x.Kind.(*hir.ValueParameterDecl)
	if !ok {
		return "?" + x.Name.String()
	}
	anns := d.annotations(a, x.Annotations)
	vv := ""
	if p.HasValOrVar {
		vv = "val "
		if p.IsVar {
			vv = "var "
		}
	}
	va := ""
	if p.IsVararg {
		va = "vararg "
	}
	ty := d.typeRef(a, p.TypeRef)
	def := ""
	if p.DefaultValue != nil {
		def = " = " + d.codeExpr(*p.DefaultValue)
	}
	return fmt.Sprintf("%s%s%s%s: %s%s", anns, va, vv, x.Name, ty, def)
}

// ---------------------------------------------------------------------------- types

func q(n bool) string {
	if n {
		return "?"
	}
	return ""
}

func (d *dumper) typeRef(a arenaView, id sema.TypeRefId) string {
	t := a.a.TypeRef(id)
	anns := d.annotations(a, t.Annotations)
	var s string
	switch k := t.Kind.(type) {
	case *hir.ImplicitTypeRef:
		s = "<implicit>"
	case *hir.ImplicitBuiltinTypeRef:
		s = "<" + k.Class.String() + ">"
	case *hir.ImplicitNullableAnyTypeRef:
		s = "<kotlin/Any?>"
	case *hir.UserTypeRef:
		parts := make([]string, len(k.Qualifier))
		for i, p := range k.Qualifier {
			if len(p.TypeArguments) == 0 {
				parts[i] = p.Name.String()
				continue
			}
			args := make([]string, len(p.TypeArguments))
			for j := range p.TypeArguments {
				args[j] = d.projection(a, &p.TypeArguments[j])
			}
			parts[i] = p.Name.String() + "<" + strings.Join(args, ", ") + ">"
		}
		s = strings.Join(parts, ".") + q(k.Nullable)
	case *hir.FunctionTypeRef:
		var ctx []string
		for _, c := range k.ContextParameters {
			ctx = append(ctx, d.typeRef(a, c))
		}
		c := ""
		if len(ctx) > 0 {
			c = "context(" + strings.Join(ctx, ", ") + ") "
		}
		recv := ""
		if k.Receiver != 0 {
			recv = d.typeRef(a, k.Receiver) + "."
		}
		params := make([]string, len(k.Parameters))
		for i, p := range k.Parameters {
			if p.Name != 0 {
				params[i] = p.Name.String() + ": " + d.typeRef(a, p.TypeRef)
			} else {
				params[i] = d.typeRef(a, p.TypeRef)
			}
		}
		ret := d.typeRef(a, k.ReturnType)
		susp := ""
		if k.IsSuspend {
			susp = "suspend "
		}
		s = fmt.Sprintf("%s%s%s(%s) -> %s", susp, c, recv, strings.Join(params, ", "), ret)
		if k.Nullable {
			s = "(" + s + ")?"
		}
	case *hir.IntersectionTypeRef:
		s = "(" + d.typeRef(a, k.Left) + " & " + d.typeRef(a, k.Right) + ")" + q(k.Nullable)
	case *hir.UnionTypeRef:
		ts := make([]string, len(k.Types))
		for i, x := range k.Types {
			ts[i] = d.typeRef(a, x)
		}
		s = "(" + strings.Join(ts, " | ") + ")" + q(k.Nullable)
	case *hir.DynamicTypeRef:
		s = "dynamic" + q(k.Nullable)
	case *hir.GeneratedTypeRef:
		if len(k.Args) == 0 {
			s = "R|" + k.Class.String() + "|"
		} else {
			args := make([]string, len(k.Args))
			for i, x := range k.Args {
				args[i] = d.typeRef(a, x)
			}
			s = "R|" + k.Class.String() + "<" + strings.Join(args, ", ") + ">|"
		}
	case *hir.TypeParameterTypeRef:
		s = "T|" + d.declByRef(a, k.Param).Name.String() + "|"
	case *hir.ResolvedTypeRef:
		s = fmt.Sprintf("R|TypeId(%d)|", uint32(k.Type))
	case *hir.ErrorTypeRef:
		s = "<ERROR: " + k.Diagnostic.Message + ">"
	}
	return anns + s
}

func (d *dumper) projection(a arenaView, p *hir.TypeProjectionRef) string {
	switch p.Kind {
	case hir.ProjStar:
		return "*"
	case hir.ProjPlaceholder:
		return "_"
	case hir.ProjIn:
		return "in " + d.typeRef(a, p.TypeRef)
	case hir.ProjOut:
		return "out " + d.typeRef(a, p.TypeRef)
	}
	return d.typeRef(a, p.TypeRef)
}

func (d *dumper) declByRef(a arenaView, r hir.DeclRef) *hir.Decl {
	if r.IsFile {
		return d.file.Arena.Decl(r.Id)
	}
	return a.a.Decl(r.Id)
}

// ---------------------------------------------------------------------------- expressions

func (d *dumper) reference(a arenaView, r *hir.Reference) string {
	switch r.Kind {
	case hir.RefNamed:
		return r.Name.String()
	case hir.RefResolved:
		return "R|" + r.Name.String() + "|"
	case hir.RefThis:
		if r.Label != 0 {
			return "this@" + r.Label.String()
		}
		return "this"
	case hir.RefImplicitThis:
		if r.ImplicitThis.IsClass {
			return "this#" + r.ImplicitThis.Class.String()
		}
		return "this#ext"
	case hir.RefSuper:
		st := d.typeRef(a, r.SuperType)
		l := ""
		if r.Label != 0 {
			l = "@" + r.Label.String()
		}
		return "super<" + st + ">" + l
	case hir.RefDelegateField:
		return "D|" + d.declByRef(a, r.Target).Name.String() + "|"
	case hir.RefToSymbol:
		return "S|" + strconv.FormatUint(uint64(r.Symbol), 10) + "|"
	case hir.RefError:
		return "<ERROR REF: " + r.Diagnostic.Message + ">"
	case hir.RefWithCandidate:
		return "C|" + r.Name.String() + "|"
	case hir.RefConeError:
		return "<ERROR " + r.Name.String() + ">"
	case hir.RefBoundThis:
		s := ""
		if r.BoundThis.IsImplicit {
			s = "<implicit>"
		}
		s += "this"
		if r.BoundThis.Label != 0 {
			s += "@" + r.BoundThis.Label.String()
		}
		return s
	}
	// Resolved forms need the symbol tables of body resolution.
	return "R|<symbol>|"
}

func (d *dumper) args(a arenaView, args []hir.Argument) string {
	parts := make([]string, len(args))
	for i, arg := range args {
		e := d.expr(a, arg.Expr)
		switch arg.Kind {
		case hir.ArgNamed:
			e = arg.Name.String() + " = " + e
		case hir.ArgSpread:
			e = "*" + e
		case hir.ArgNamedSpread:
			e = arg.Name.String() + " = *" + e
		case hir.ArgTrailingLambda:
			e = "trailing " + e
		}
		parts[i] = e
	}
	return strings.Join(parts, ", ")
}

func (d *dumper) typeArgs(a arenaView, ta []hir.TypeProjectionRef) string {
	if len(ta) == 0 {
		return ""
	}
	parts := make([]string, len(ta))
	for i := range ta {
		parts[i] = d.projection(a, &ta[i])
	}
	return "<" + strings.Join(parts, ", ") + ">"
}

func indented(s string, extra int) string {
	pad := strings.Repeat("  ", extra)
	lines := rustLines(s)
	for i, l := range lines {
		lines[i] = pad + l
	}
	return strings.Join(lines, "\n")
}

func (d *dumper) stmt(a arenaView, s hir.Stmt) string {
	if !s.IsDecl {
		return d.expr(a, s.Expr)
	}
	return d.declToString(a, s.Decl)
}

func (d *dumper) declToString(a arenaView, id sema.DeclId) string {
	saved := d.out.String()
	savedIndent := d.indent
	d.out.Reset()
	d.indent = 0
	d.decl(a, id)
	d.indent = savedIndent
	s := d.out.String()
	d.out.Reset()
	d.out.WriteString(saved)
	return strings.TrimRight(s, " \t\n\r")
}

func (d *dumper) block(a arenaView, statements []hir.Stmt) string {
	if len(statements) == 0 {
		return "{ }"
	}
	var s strings.Builder
	s.WriteString("{\n")
	for _, st := range statements {
		s.WriteString(indented(d.stmt(a, st), 1))
		s.WriteByte('\n')
	}
	s.WriteByte('}')
	return s.String()
}

func (d *dumper) anonymousFunction(a arenaView, id sema.DeclId) string {
	x := a.a.Decl(id)
	f, ok := x.Kind.(*hir.AnonymousFunctionDecl)
	if !ok {
		return "?"
	}
	params := d.params(a, f.ValueParameters)
	label := ""
	if f.Label != nil {
		label = f.Label.Name.String() + "@"
	}
	ms := mods(x.Modifiers)
	body := ""
	if f.Body != nil {
		body = d.codeExpr(*f.Body)
	}
	if f.IsLambda {
		arrow := ""
		if f.HasExplicitParameterList {
			arrow = params + " -> "
		}
		return ms + label + "lambda " + arrow + body
	}
	ret := d.typeRef(a, f.ReturnType)
	return fmt.Sprintf("%s%sfun(%s): %s %s", ms, label, params, ret, body)
}

func (d *dumper) returnTarget(a arenaView, t hir.ReturnTarget) string {
	if t.Kind == hir.ReturnError {
		return "@<ERROR " + t.Diagnostic.String() + ">"
	}
	x := d.declByRef(a, t.Function)
	if f, ok := x.Kind.(*hir.AnonymousFunctionDecl); ok {
		if f.Label != nil {
			return "@" + f.Label.Name.String()
		}
		return "@<anonymous>"
	}
	return "@" + x.Name.String()
}

func loopTarget(t hir.LoopTarget) string {
	if t.Kind == hir.LoopTargetLoop {
		return fmt.Sprintf("@<loop#%d>", t.Loop.Idx())
	}
	return "@<ERROR " + t.Diagnostic.String() + ">"
}

func labelPrefix(l *hir.Label) string {
	if l == nil {
		return ""
	}
	return l.Name.String() + "@"
}

var augNames = [...]string{"+=", "-=", "*=", "/=", "%="}

func (d *dumper) expr(a arenaView, id sema.ExprId) string {
	e := a.a.Expr(id)
	anns := d.annotations(a, a.a.Annotations(id))
	src := ""
	if d.tree != nil {
		src = d.src(e.Source)
	}
	var s string
	switch k := e.Kind.(type) {
	case *hir.Literal:
		var v string
		switch k.Value.Kind {
		case hir.ValNull:
			v = "null"
		case hir.ValBool:
			v = strconv.FormatBool(k.Value.I != 0)
		case hir.ValChar:
			c := rune(k.Value.I)
			if c >= 0xD800 && c <= 0xDFFF || c > utf8.MaxRune {
				v = fmt.Sprintf("'\\u%04x'", c)
			} else {
				v = "'" + string(rsdebug.AppendEscapedChar(nil, c)) + "'"
			}
		case hir.ValInteger:
			v = strconv.FormatInt(k.Value.I, 10)
		case hir.ValFloat:
			v = string(rsdebug.AppendDisplayFloat(nil, k.Value.F, 32)) + "f"
		case hir.ValDouble:
			v = string(rsdebug.AppendFloat(nil, k.Value.F, 64))
		case hir.ValString:
			v = k.Prefix + string(rsdebug.AppendQuoted(nil, k.Value.S))
		}
		switch k.Kind {
		case hir.LitLong:
			v += "L"
		case hir.LitUnsignedLong:
			v += "uL"
		case hir.LitUnsignedIntegerLiteral:
			v += "u"
		}
		s = v
	case *hir.StringConcatenation:
		parts := make([]string, len(k.Arguments))
		for i, x := range k.Arguments {
			parts[i] = d.expr(a, x)
		}
		f := ""
		if k.IsFoldedStrings {
			f = " folded"
		}
		s = "<strcat" + f + ">(" + strings.Join(parts, ", ") + ")"
	case *hir.QualifiedAccess:
		r := ""
		if k.ExplicitReceiver != 0 {
			r = d.expr(a, k.ExplicitReceiver) + "."
		}
		s = r + d.reference(a, &k.Callee) + d.typeArgs(a, k.TypeArguments)
	case *hir.Call:
		r := ""
		if k.ExplicitReceiver != 0 {
			r = d.expr(a, k.ExplicitReceiver) + "."
		}
		c := d.reference(a, &k.Callee)
		ta := d.typeArgs(a, k.TypeArguments)
		args := d.args(a, k.Arguments)
		marker := ""
		switch {
		case k.IsImplicitInvoke:
			marker = "!implicit"
		case k.Origin == hir.OriginOperator:
			marker = "!op"
		case k.Origin == hir.OriginInfix:
			marker = "!infix"
		}
		s = r + c + marker + ta + "(" + args + ")"
	case *hir.ComponentCall:
		s = fmt.Sprintf("%s.component%d()", d.expr(a, k.Receiver), k.Index)
	case *hir.Block:
		s = d.block(a, k.Statements)
	case *hir.When:
		subj := ""
		if k.SubjectVariable != 0 {
			subj = " (" + d.stmt(a, hir.DeclStmt(k.SubjectVariable)) + ")"
		}
		var b strings.Builder
		b.WriteString("when" + subj + " {\n")
		for _, br := range k.Branches {
			c := d.expr(a, br.Condition)
			r := d.expr(a, br.Result)
			b.WriteString(indented(c+" -> "+r, 1))
			b.WriteByte('\n')
		}
		b.WriteByte('}')
		s = b.String()
	case *hir.WhenSubject:
		s = "$subj$"
	case *hir.ElseIfTrue:
		s = "else"
	case *hir.Try:
		var b strings.Builder
		b.WriteString("try " + d.expr(a, k.Block))
		for _, c := range k.Catches {
			p := d.stmt(a, hir.DeclStmt(c.Parameter))
			bl := d.expr(a, c.Block)
			b.WriteString(" catch (" + p + ") " + bl)
		}
		if k.Finally != 0 {
			b.WriteString(" finally " + d.expr(a, k.Finally))
		}
		s = b.String()
	case *hir.While:
		s = fmt.Sprintf("%swhile#%d (%s) %s", labelPrefix(k.Label), id.Idx(), d.expr(a, k.Condition), d.expr(a, k.Block))
	case *hir.DoWhile:
		s = fmt.Sprintf("%sdo#%d %s while (%s)", labelPrefix(k.Label), id.Idx(), d.expr(a, k.Block), d.expr(a, k.Condition))
	case *hir.Break:
		s = "break" + loopTarget(k.Target)
	case *hir.Continue:
		s = "continue" + loopTarget(k.Target)
	case *hir.Return:
		s = "^" + d.returnTarget(a, k.Target) + " " + d.expr(a, k.Result)
	case *hir.Throw:
		s = "throw " + d.expr(a, k.Exception)
	case *hir.Assignment:
		s = d.expr(a, k.LValue) + " = " + d.expr(a, k.RValue)
	case *hir.AugmentedAssignment:
		s = d.expr(a, k.Lhs) + " " + augNames[k.Op] + " " + d.expr(a, k.Rhs)
	case *hir.IndexedAccessAugmentedAssignment:
		s = "<indexed>" + d.expr(a, k.LhsGetCall) + " " + augNames[k.Op] + " " + d.expr(a, k.Rhs)
	case *hir.IncrementDecrement:
		x := d.expr(a, k.Expression)
		if k.IsPrefix {
			s = "<" + k.OperationName.String() + "-prefix>(" + x + ")"
		} else {
			s = "<" + k.OperationName.String() + "-postfix>(" + x + ")"
		}
	case *hir.TypeOperatorCall:
		o := [...]string{"is", "!is", "as", "as?"}[k.Op]
		s = "(" + d.expr(a, k.Argument) + " " + o + " " + d.typeRef(a, k.TypeRef) + ")"
	case *hir.Equality:
		o := [...]string{"==", "!=", "===", "!=="}[k.Op]
		s = "(" + d.expr(a, k.Left) + " " + o + " " + d.expr(a, k.Right) + ")"
	case *hir.Comparison:
		o := [...]string{"<", ">", "<=", ">="}[k.Op]
		s = "CMP(" + o + ", " + d.expr(a, k.CompareToCall) + ")"
	case *hir.BooleanOperator:
		o := "||"
		if k.IsAnd {
			o = "&&"
		}
		s = "(" + d.expr(a, k.Left) + " " + o + " " + d.expr(a, k.Right) + ")"
	case *hir.Elvis:
		s = "(" + d.expr(a, k.Lhs) + " ?: " + d.expr(a, k.Rhs) + ")"
	case *hir.SafeCall:
		op := "!."
		if k.Kind == hir.NullSafe {
			op = "?."
		}
		s = d.expr(a, k.Receiver) + op + "{ " + d.expr(a, k.Selector) + " }"
	case *hir.CheckedSafeCallSubject:
		s = "$subj$"
	case *hir.CheckNotNull:
		s = d.expr(a, k.Argument) + "!!"
	case *hir.AnonymousFunctionExpr:
		s = d.anonymousFunction(a, k.Decl)
	case *hir.AnonymousObjectExpr:
		s = d.declToString(a, k.Decl)
	case *hir.CallableReference:
		r := ""
		if k.ExplicitReceiver != 0 {
			r = d.expr(a, k.ExplicitReceiver)
		}
		s = r + q(k.HasQuestionMarkAtLhs) + "::" + d.reference(a, &k.Callee)
	case *hir.GetClass:
		s = d.expr(a, k.Argument) + "::class"
	case *hir.ResolvedQualifierExpr:
		c := ""
		if k.Q.ClassId != 0 {
			c = k.Q.ClassId.String()
		}
		s = "Q|" + k.Q.Package.String() + "/" + c + "|"
	case *hir.SmartCast:
		s = fmt.Sprintf("SC<TypeId(%d)>(%s)", uint32(k.SmartcastType), d.expr(a, k.Original))
	case *hir.VarargArguments:
		el := make([]string, len(k.Arguments))
		for i, x := range k.Arguments {
			el[i] = d.expr(a, x)
		}
		s = "vararg(" + strings.Join(el, ", ") + ")"
	case *hir.FunctionTypeConversion:
		kind := "SamConversion"
		if k.Kind == hir.SuspendConversion {
			kind = "SuspendConversion"
		}
		s = "<" + kind + ">(" + d.expr(a, k.Expression) + ")"
	case *hir.ResolvedReifiedParameterReference:
		s = "R|" + k.Param.Data().Name.String() + "|"
	case *hir.InaccessibleReceiver:
		s = fmt.Sprintf("<inaccessible %v %v>", k.Bound, k.Kind)
	case *hir.IntegerLiteralOperatorCall:
		s = d.expr(a, k.Call)
	case *hir.CollectionLiteral:
		el := make([]string, len(k.Elements))
		for i, x := range k.Elements {
			el[i] = d.expr(a, x)
		}
		s = "[" + strings.Join(el, ", ") + "]"
	case *hir.DelegatedConstructorCall:
		ty := d.typeRef(a, k.ConstructedType)
		args := d.args(a, k.Arguments)
		kw := "super"
		if k.IsThis {
			kw = "this"
		}
		s = kw + "<" + ty + ">(" + args + ")"
	case *hir.MultiDelegatedConstructorCall:
		c := make([]string, len(k.Calls))
		for i, x := range k.Calls {
			c[i] = d.expr(a, x)
		}
		s = "<multi>(" + strings.Join(c, ", ") + ")"
	case *hir.AnnotationCall:
		target := ""
		if k.UseSiteTarget != hir.TargetNone {
			target = k.UseSiteTarget.String() + ":"
		}
		ty := d.typeRef(a, k.TypeRef)
		ba := d.bodyArena(k.ArgumentsBody)
		args := d.args(ba, k.Arguments)
		err := ""
		if k.Error != nil {
			err = "<ERROR " + k.Error.Kind.String() + ">"
		}
		if len(k.Arguments) == 0 {
			args = ""
		} else {
			args = "(" + args + ")"
		}
		s = "@" + err + target + ty + args
	case *hir.WrappedDelegate:
		s = "<delegate>(" + d.expr(a, k.Expression) + ")"
	case *hir.DesugaredAssignmentValueReference:
		s = "<lvalue>(" + d.expr(a, k.Expression) + ")"
	case *hir.Unit:
		s = "Unit"
	case *hir.Stub:
		s = "<stub>"
	case *hir.QualifiedErrorAccess:
		s = "<ERROR " + k.Diagnostic.Message + ">(" + d.expr(a, k.Receiver) + "." + d.expr(a, k.Selector) + ")"
	case *hir.ErrorExpr:
		inner := ""
		switch {
		case k.Expression != 0:
			inner = " " + d.expr(a, k.Expression)
		case k.HasNonExpression:
			inner = " " + d.stmt(a, k.NonExpression)
		}
		s = "<ERROR " + k.Diagnostic.Kind.String() + ": " + k.Diagnostic.Message + inner + ">"
	}
	return anns + s + src
}
