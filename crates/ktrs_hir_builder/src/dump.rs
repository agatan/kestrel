//! Compact textual dump of a [`HirFile`] (in the spirit of FIR's `FirRenderer`), for tests and
//! debugging.
//!
//! Expressions are printed Kotlin-like with the desugarings made explicit:
//! `R|x|` is a reference resolved by the raw builder, `D|p|` a delegate field reference,
//! `a?.{ $subj$.b }` a safe call, `when (...) { ... }` covers `if`, `^f expr` is a return to
//! `f`, `break@<loop#n>` names the loop expression. With `with_sources`, every node is followed
//! by the CST node text of its source (and the `KtFakeSourceElementKind` of synthetic nodes).

use std::fmt::Write;

use ktrs_sema::hir::*;
use ktrs_syntax::{NodeId, SyntaxTree};

/// Dumps the file without sources.
pub fn hir_dump(file: &HirFile) -> String {
    Dumper::new(file, None).run()
}

/// Dumps the file with the source text/kind of every declaration and desugared expression.
pub fn hir_dump_with_sources(file: &HirFile, tree: &SyntaxTree) -> String {
    Dumper::new(file, Some(tree)).run()
}

#[derive(Clone, Copy)]
struct Arena<'a> {
    exprs: &'a [Expr],
    decls: &'a [Decl],
    type_refs: &'a [TypeRef],
    expr_annotations: &'a ExprAnnotations,
    body: Option<BodyId>,
}

struct Dumper<'a> {
    file: &'a HirFile,
    tree: Option<&'a SyntaxTree>,
    out: String,
    indent: usize,
}

impl<'a> Dumper<'a> {
    fn new(file: &'a HirFile, tree: Option<&'a SyntaxTree>) -> Self {
        Dumper { file, tree, out: String::new(), indent: 0 }
    }

    fn file_arena(&self) -> Arena<'a> {
        Arena { exprs: &self.file.exprs, decls: &self.file.decls, type_refs: &self.file.type_refs, expr_annotations: &self.file.expr_annotations, body: None }
    }

    fn body_arena(&self, id: BodyId) -> Arena<'a> {
        let b = &self.file.bodies[id.idx()];
        Arena { exprs: &b.exprs, decls: &b.decls, type_refs: &b.type_refs, expr_annotations: &b.expr_annotations, body: Some(id) }
    }

    fn run(mut self) -> String {
        let fa = self.file_arena();
        let _ = writeln!(self.out, "FILE package {}", self.file.package);
        for i in &self.file.imports {
            let fq = i.fq_name.map(|f| f.to_string()).unwrap_or_else(|| "<error>".into());
            let _ = write!(self.out, "import {fq}{}", if i.is_all_under { ".*" } else { "" });
            if let Some(a) = i.alias {
                let _ = write!(self.out, " as {a}");
            }
            self.out.push('\n');
        }
        for a in self.file.file_annotations.clone() {
            let s = self.expr(fa, a);
            let _ = writeln!(self.out, "{s}");
        }
        for d in self.file.declarations.clone() {
            self.decl(fa, d);
        }
        self.out
    }

    fn line(&mut self, s: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn src(&self, s: Source) -> String {
        let mut out = String::new();
        if let SrcKind::Desugared(d) = s.kind {
            let _ = write!(out, " {{{d:?}}}");
        }
        if let Some(t) = self.tree {
            if !s.node.is_none() && (s.node.0 as usize) < t.len() {
                let text = t.node_text(NodeId(s.node.0));
                let text: String = text.chars().take(40).map(|c| if c == '\n' { ' ' } else { c }).collect();
                let _ = write!(out, " `{text}`");
            }
        }
        out
    }

    fn mods(m: Modifiers) -> String {
        let names = m.names();
        if names.is_empty() {
            String::new()
        } else {
            format!("{} ", names.join(" ").to_lowercase())
        }
    }

    fn code_expr(&mut self, c: Code) -> String {
        let a = self.body_arena(c.body);
        self.expr(a, c.root)
    }

    fn annotations(&mut self, a: Arena<'a>, ids: &[ExprId]) -> String {
        let mut s = String::new();
        for id in ids {
            s.push_str(&self.expr(a, *id));
            s.push(' ');
        }
        s
    }

    // ----------------------------------------------------------------------- declarations

    fn decl(&mut self, a: Arena<'a>, id: DeclId) {
        let d = &a.decls[id.idx()];
        let anns = self.annotations(a, &d.annotations);
        let mods = Self::mods(d.modifiers);
        let origin = if d.origin == DeclOrigin::Source { String::new() } else { format!("[{:?}] ", d.origin) };
        let src = self.src(d.source);
        let head = format!("{origin}{anns}{mods}");
        match &d.kind {
            DeclKind::Class(c) | DeclKind::AnonymousObject(c) => {
                let kw = if matches!(d.kind, DeclKind::AnonymousObject(_)) { "object" } else { "class" };
                let tps = self.type_params(a, &c.type_parameters);
                let supers: Vec<String> = c.super_types.iter().map(|t| self.type_ref(a, *t)).collect();
                self.line(&format!("{head}{kw}:{:?} {}{tps} : {} {}{src} {{", c.class_kind, c.class_id, supers.join(", "), if c.is_local { "local" } else { "" }));
                self.indent += 1;
                for m in c.declarations.clone() {
                    self.decl(a, m);
                }
                self.indent -= 1;
                self.line("}");
            }
            DeclKind::TypeAlias { type_parameters, expanded, .. } => {
                let tps = self.type_params(a, type_parameters);
                let e = self.type_ref(a, *expanded);
                self.line(&format!("{head}typealias {}{tps} = {e}{src}", d.name));
            }
            DeclKind::Function(f) => {
                let tps = self.type_params(a, &f.type_parameters);
                let recv = f.receiver.as_ref().map(|r| format!("{}.", self.type_ref(a, r.type_ref))).unwrap_or_default();
                let params = self.params(a, &f.value_parameters);
                let ctx = self.context(a, &f.context_parameters);
                let ret = self.type_ref(a, f.return_type);
                let contract = self.contract(&f.contract);
                self.body_line(&format!("{head}{ctx}fun {tps}{recv}{}({params}): {ret}{contract}{src}", d.name), f.body);
            }
            DeclKind::Constructor(c) => {
                let params = self.params(a, &c.value_parameters);
                let ret = self.type_ref(a, c.return_type);
                let deleg = c.delegated_call.map(|dc| format!(" : {}", self.code_expr(dc))).unwrap_or_default();
                let kind = if c.is_error { "error-constructor" } else if c.is_primary { "primary-constructor" } else { "constructor" };
                self.body_line(&format!("{head}{kind}({params}): {ret}{deleg}{src}"), c.body);
            }
            DeclKind::Property(p) => {
                let kw = if p.is_var { "var" } else { "val" };
                let recv = p.receiver.as_ref().map(|r| format!("{}.", self.type_ref(a, r.type_ref))).unwrap_or_default();
                let tps = self.type_params(a, &p.type_parameters);
                let ty = self.type_ref(a, p.return_type);
                let mut flags = Vec::new();
                if p.is_local {
                    flags.push("local");
                }
                if p.is_destructuring_container {
                    flags.push("destructuring-container");
                }
                if p.is_catch_parameter {
                    flags.push("catch-parameter");
                }
                if p.is_for_loop_parameter {
                    flags.push("for-loop-parameter");
                }
                if p.from_parameter.is_some() {
                    flags.push("from-parameter");
                }
                let flags = if flags.is_empty() { String::new() } else { format!(" [{}]", flags.join(",")) };
                let init = p.initializer.map(|c| format!(" = {}", self.code_expr(c))).unwrap_or_default();
                let delegate = p.delegate.map(|c| format!(" by {}", self.code_expr(c))).unwrap_or_default();
                let accessors: Vec<DeclId> = [p.getter, p.setter, p.backing_field].into_iter().flatten().collect();
                let show_accessors = accessors.iter().any(|x| match &a.decls[x.idx()].kind {
                    DeclKind::PropertyAccessor(acc) => !acc.is_default || !a.decls[x.idx()].annotations.is_empty(),
                    DeclKind::BackingField { is_default, .. } => !is_default,
                    _ => false,
                });
                self.line(&format!("{head}{kw} {tps}{recv}{}: {ty}{init}{delegate}{flags}{src}", d.name));
                if show_accessors {
                    self.indent += 1;
                    for x in accessors {
                        self.decl(a, x);
                    }
                    self.indent -= 1;
                }
            }
            DeclKind::PropertyAccessor(acc) => {
                let params = self.params(a, &acc.value_parameters);
                let ret = self.type_ref(a, acc.return_type);
                let kw = if acc.is_getter { "get" } else { "set" };
                let default = if acc.is_default { " [default]" } else { "" };
                self.body_line(&format!("{head}{kw}({params}): {ret}{default}{src}"), acc.body);
            }
            DeclKind::BackingField { type_ref, initializer, .. } => {
                let ty = self.type_ref(a, *type_ref);
                let init = initializer.map(|c| format!(" = {}", self.code_expr(c))).unwrap_or_default();
                self.line(&format!("{head}field: {ty}{init}{src}"));
            }
            DeclKind::Field { type_ref, initializer } => {
                let ty = self.type_ref(a, *type_ref);
                let init = self.code_expr(*initializer);
                self.line(&format!("{head}field {}: {ty} = {init}{src}", d.name));
            }
            DeclKind::ValueParameter(_) | DeclKind::TypeParameter(_) => {
                let s = if matches!(d.kind, DeclKind::ValueParameter(_)) { self.param(a, id) } else { self.type_params(a, &[id]) };
                self.line(&format!("{s}{src}"));
            }
            DeclKind::EnumEntry { initializer, .. } => {
                self.line(&format!("{head}enum entry {}{src}", d.name));
                if let Some(c) = initializer {
                    let s = self.code_expr(*c);
                    self.indent += 1;
                    self.line(&format!("= {s}"));
                    self.indent -= 1;
                }
            }
            DeclKind::AnonymousInitializer { body } => self.body_line(&format!("{head}init{src}"), *body),
            DeclKind::AnonymousFunction(_) => {
                let s = self.anonymous_function(a, id);
                self.line(&s);
            }
            DeclKind::DanglingModifierList { .. } => self.line(&format!("{head}<dangling modifier list>{src}")),
        }
    }

    fn body_line(&mut self, head: &str, body: Option<Code>) {
        match body {
            None => self.line(head),
            Some(c) => {
                let s = self.code_expr(c);
                let mut lines = s.lines();
                let first = lines.next().unwrap_or("");
                self.line(&format!("{head} {first}"));
                for l in lines {
                    self.line(l);
                }
            }
        }
    }

    fn contract(&mut self, c: &Option<Box<ContractDescription>>) -> String {
        match c.as_deref() {
            None => String::new(),
            Some(ContractDescription::Raw { effects, .. }) => {
                let e: Vec<String> = effects.iter().map(|c| self.code_expr(*c)).collect();
                format!(" contract [{}]", e.join(", "))
            }
            Some(ContractDescription::LegacyRaw { diagnostic, .. }) => format!(" contract <legacy{}>", diagnostic.map(|d| format!(" {d:?}")).unwrap_or_default()),
        }
    }

    fn type_params(&mut self, a: Arena<'a>, ids: &[DeclId]) -> String {
        if ids.is_empty() {
            return String::new();
        }
        let mut parts = Vec::new();
        for id in ids {
            let d = &a.decls[id.idx()];
            if let DeclKind::TypeParameter(tp) = &d.kind {
                let bounds: Vec<String> = tp.bounds.iter().map(|b| self.type_ref(a, *b)).collect();
                let v = match tp.variance {
                    ktrs_sema::types::Variance::In => "in ",
                    ktrs_sema::types::Variance::Out => "out ",
                    ktrs_sema::types::Variance::Invariant => "",
                };
                let r = if tp.is_reified { "reified " } else { "" };
                parts.push(format!("{r}{v}{} : {}", d.name, bounds.join(" & ")));
            }
        }
        format!("<{}> ", parts.join(", "))
    }

    fn params(&mut self, a: Arena<'a>, ids: &[DeclId]) -> String {
        ids.iter().map(|p| self.param(a, *p)).collect::<Vec<_>>().join(", ")
    }

    fn context(&mut self, a: Arena<'a>, ids: &[DeclId]) -> String {
        if ids.is_empty() {
            String::new()
        } else {
            format!("context({}) ", self.params(a, ids))
        }
    }

    fn param(&mut self, a: Arena<'a>, id: DeclId) -> String {
        let d = &a.decls[id.idx()];
        let DeclKind::ValueParameter(p) = &d.kind else { return format!("?{}", d.name) };
        let anns = self.annotations(a, &d.annotations);
        let vv = match p.val_or_var {
            Some(true) => "var ",
            Some(false) => "val ",
            None => "",
        };
        let va = if p.is_vararg { "vararg " } else { "" };
        let ty = self.type_ref(a, p.type_ref);
        let def = p.default_value.map(|c| format!(" = {}", self.code_expr(c))).unwrap_or_default();
        format!("{anns}{va}{vv}{}: {ty}{def}", d.name)
    }

    // ----------------------------------------------------------------------- types

    fn type_ref(&mut self, a: Arena<'a>, id: TypeRefId) -> String {
        let t = &a.type_refs[id.idx()];
        let anns = self.annotations(a, &t.annotations);
        let q = |n: bool| if n { "?" } else { "" };
        let s = match &t.kind {
            TypeRefKind::Implicit => "<implicit>".to_string(),
            TypeRefKind::ImplicitBuiltin(c) => format!("<{c}>"),
            TypeRefKind::ImplicitNullableAny => "<kotlin/Any?>".to_string(),
            TypeRefKind::User { qualifier, nullable } => {
                let parts: Vec<String> = qualifier
                    .iter()
                    .map(|p| {
                        if p.type_arguments.is_empty() {
                            p.name.to_string()
                        } else {
                            let args: Vec<String> = p.type_arguments.iter().map(|x| self.projection(a, x)).collect();
                            format!("{}<{}>", p.name, args.join(", "))
                        }
                    })
                    .collect();
                format!("{}{}", parts.join("."), q(*nullable))
            }
            TypeRefKind::Function { receiver, context_parameters, parameters, return_type, is_suspend, nullable } => {
                let ctx: Vec<String> = context_parameters.iter().map(|c| self.type_ref(a, *c)).collect();
                let ctx = if ctx.is_empty() { String::new() } else { format!("context({}) ", ctx.join(", ")) };
                let recv = receiver.map(|r| format!("{}.", self.type_ref(a, r))).unwrap_or_default();
                let params: Vec<String> = parameters
                    .iter()
                    .map(|p| match p.name {
                        Some(n) => format!("{n}: {}", self.type_ref(a, p.type_ref)),
                        None => self.type_ref(a, p.type_ref),
                    })
                    .collect();
                let ret = self.type_ref(a, *return_type);
                let s = format!("{}{ctx}{recv}({}) -> {ret}", if *is_suspend { "suspend " } else { "" }, params.join(", "));
                if *nullable {
                    format!("({s})?")
                } else {
                    s
                }
            }
            TypeRefKind::Intersection { left, right, nullable } => format!("({} & {}){}", self.type_ref(a, *left), self.type_ref(a, *right), q(*nullable)),
            TypeRefKind::Union { types, nullable } => {
                let ts: Vec<String> = types.iter().map(|x| self.type_ref(a, *x)).collect();
                format!("({}){}", ts.join(" | "), q(*nullable))
            }
            TypeRefKind::Dynamic { nullable } => format!("dynamic{}", q(*nullable)),
            TypeRefKind::Generated { class, args } => {
                if args.is_empty() {
                    format!("R|{class}|")
                } else {
                    let a2: Vec<String> = args.iter().map(|x| self.type_ref(a, *x)).collect();
                    format!("R|{class}<{}>|", a2.join(", "))
                }
            }
            TypeRefKind::TypeParameter(r) => {
                let d = self.decl_by_ref(a, *r);
                format!("T|{}|", d.name)
            }
            TypeRefKind::Resolved(t) => format!("R|{t:?}|"),
            TypeRefKind::Error { diagnostic, .. } => format!("<ERROR: {}>", diagnostic.message),
        };
        format!("{anns}{s}")
    }

    fn projection(&mut self, a: Arena<'a>, p: &TypeProjectionRef) -> String {
        match p {
            TypeProjectionRef::Star(_) => "*".into(),
            TypeProjectionRef::Placeholder(_) => "_".into(),
            TypeProjectionRef::Invariant(t, _) => self.type_ref(a, *t),
            TypeProjectionRef::In(t, _) => format!("in {}", self.type_ref(a, *t)),
            TypeProjectionRef::Out(t, _) => format!("out {}", self.type_ref(a, *t)),
        }
    }

    fn decl_by_ref(&self, a: Arena<'a>, r: DeclRef) -> &'a Decl {
        match r {
            DeclRef::Local(id) => &a.decls[id.idx()],
            DeclRef::File(id) => &self.file.decls[id.idx()],
        }
    }

    // ----------------------------------------------------------------------- expressions

    fn reference(&mut self, a: Arena<'a>, r: &Reference) -> String {
        match r {
            Reference::Named { name, .. } => name.to_string(),
            Reference::Resolved { name, .. } => format!("R|{name}|"),
            Reference::This { label, .. } => match label {
                Some(l) => format!("this@{l}"),
                None => "this".into(),
            },
            Reference::ImplicitThis(t) => match t {
                ImplicitThisTarget::ExtensionReceiver(_) => "this#ext".into(),
                ImplicitThisTarget::Class(c) => format!("this#{c}"),
            },
            Reference::Super { label, super_type, .. } => {
                let st = self.type_ref(a, *super_type);
                format!("super<{st}>{}", label.map(|l| format!("@{l}")).unwrap_or_default())
            }
            Reference::DelegateField { property, .. } => format!("D|{}|", self.decl_by_ref(a, *property).name),
            Reference::ToSymbol(s) => format!("S|{}|", s.0),
            Reference::Error { diagnostic, .. } => format!("<ERROR REF: {}>", diagnostic.message),
            Reference::WithCandidate { name, .. } => format!("C|{name}|"),
            Reference::ResolvedNamed { symbol, .. } => format!("R|{}|", render_symbol(*symbol)),
            Reference::ResolvedError { symbol, .. } => format!("<ERROR R|{}|>", render_symbol(*symbol)),
            Reference::ConeError { name, .. } => format!("<ERROR {name}>"),
            Reference::BoundThis(t) => {
                format!("{}this{}", if t.is_implicit { "<implicit>" } else { "" }, t.label.map(|l| format!("@{l}")).unwrap_or_default())
            }
        }
    }

    fn args(&mut self, a: Arena<'a>, args: &[Argument]) -> String {
        args.iter()
            .map(|arg| {
                let e = self.expr(a, arg.expr);
                match &arg.kind {
                    ArgumentKind::Positional => e,
                    ArgumentKind::Named(n) => format!("{n} = {e}"),
                    ArgumentKind::Spread => format!("*{e}"),
                    ArgumentKind::NamedSpread(n) => format!("{n} = *{e}"),
                    ArgumentKind::TrailingLambda => format!("trailing {e}"),
                }
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn type_args(&mut self, a: Arena<'a>, ta: &[TypeProjectionRef]) -> String {
        if ta.is_empty() {
            String::new()
        } else {
            format!("<{}>", ta.iter().map(|p| self.projection(a, p)).collect::<Vec<_>>().join(", "))
        }
    }

    fn indented(&self, s: &str, extra: usize) -> String {
        let pad = "  ".repeat(extra);
        s.lines().map(|l| format!("{pad}{l}")).collect::<Vec<_>>().join("\n")
    }

    fn stmt(&mut self, a: Arena<'a>, s: Stmt) -> String {
        match s {
            Stmt::Expr(e) => self.expr(a, e),
            Stmt::Decl(d) => {
                let saved = std::mem::take(&mut self.out);
                let saved_indent = self.indent;
                self.indent = 0;
                self.decl(a, d);
                self.indent = saved_indent;
                let s = std::mem::replace(&mut self.out, saved);
                s.trim_end().to_string()
            }
        }
    }

    fn block(&mut self, a: Arena<'a>, statements: &[Stmt]) -> String {
        if statements.is_empty() {
            return "{ }".into();
        }
        let mut s = String::from("{\n");
        for st in statements {
            let x = self.stmt(a, *st);
            s.push_str(&self.indented(&x, 1));
            s.push('\n');
        }
        s.push('}');
        s
    }

    fn anonymous_function(&mut self, a: Arena<'a>, id: DeclId) -> String {
        let d = &a.decls[id.idx()];
        let DeclKind::AnonymousFunction(f) = &d.kind else { return "?".into() };
        let params = self.params(a, &f.value_parameters);
        let label = f.label.map(|l| format!("{}@", l.name)).unwrap_or_default();
        let mods = Self::mods(d.modifiers);
        let body = f.body.map(|c| self.code_expr(c)).unwrap_or_default();
        if f.is_lambda {
            let arrow = if f.has_explicit_parameter_list { format!("{params} -> ") } else { String::new() };
            format!("{mods}{label}lambda {arrow}{body}")
        } else {
            let ret = self.type_ref(a, f.return_type);
            format!("{mods}{label}fun({params}): {ret} {body}")
        }
    }

    fn return_target(&self, a: Arena<'a>, t: ReturnTarget) -> String {
        match t {
            ReturnTarget::Function(r) | ReturnTarget::AnonymousFunction(r) => {
                let d = self.decl_by_ref(a, r);
                match &d.kind {
                    DeclKind::AnonymousFunction(f) => format!("@{}", f.label.map(|l| l.name.to_string()).unwrap_or_else(|| "<anonymous>".into())),
                    _ => format!("@{}", d.name),
                }
            }
            ReturnTarget::Error(k) => format!("@<ERROR {k:?}>"),
        }
    }

    fn loop_target(t: LoopTarget) -> String {
        match t {
            LoopTarget::Loop(e) => format!("@<loop#{}>", e.raw()),
            LoopTarget::Error(k) => format!("@<ERROR {k:?}>"),
        }
    }

    fn expr(&mut self, a: Arena<'a>, id: ExprId) -> String {
        let e = &a.exprs[id.idx()];
        let anns = self.annotations(a, a.expr_annotations.get(&id).map_or(&[], |v| &v[..]));
        let src = if self.tree.is_some() || matches!(e.source.kind, SrcKind::Desugared(_)) && self.tree.is_some() { self.src(e.source) } else { String::new() };
        let s = match &e.kind {
            ExprKind::Literal { kind, value, prefix } => {
                let v = match value {
                    LiteralValue::Null => "null".to_string(),
                    LiteralValue::Bool(b) => b.to_string(),
                    LiteralValue::Char(c) => format!("'{}'", char::from_u32(*c).map(|c| c.escape_debug().to_string()).unwrap_or_else(|| format!("\\u{c:04x}"))),
                    LiteralValue::Integer(i) => i.to_string(),
                    LiteralValue::Float(f) => format!("{f}f"),
                    LiteralValue::Double(d) => format!("{d:?}"),
                    LiteralValue::String(s) => format!("{}{:?}", prefix.as_deref().unwrap_or(""), s),
                };
                match kind {
                    LiteralKind::Long => format!("{v}L"),
                    LiteralKind::UnsignedLong => format!("{v}uL"),
                    LiteralKind::UnsignedIntegerLiteral => format!("{v}u"),
                    _ => v,
                }
            }
            ExprKind::StringConcatenation { arguments, is_folded_strings, .. } => {
                let parts: Vec<String> = arguments.iter().map(|x| self.expr(a, *x)).collect();
                format!("<strcat{}>({})", if *is_folded_strings { " folded" } else { "" }, parts.join(", "))
            }
            ExprKind::QualifiedAccess { callee, explicit_receiver, type_arguments, .. } => {
                let r = explicit_receiver.map(|x| format!("{}.", self.expr(a, x))).unwrap_or_default();
                let c = self.reference(a, callee);
                let ta = self.type_args(a, type_arguments);
                format!("{r}{c}{ta}")
            }
            ExprKind::Call { callee, explicit_receiver, type_arguments, arguments, origin, is_implicit_invoke, .. } => {
                let r = explicit_receiver.map(|x| format!("{}.", self.expr(a, x))).unwrap_or_default();
                let c = self.reference(a, callee);
                let ta = self.type_args(a, type_arguments);
                let args = self.args(a, arguments);
                let marker = match (origin, is_implicit_invoke) {
                    (_, true) => "!implicit",
                    (CallOrigin::Operator, _) => "!op",
                    (CallOrigin::Infix, _) => "!infix",
                    _ => "",
                };
                format!("{r}{c}{marker}{ta}({args})")
            }
            ExprKind::ComponentCall { receiver, index, .. } => format!("{}.component{index}()", self.expr(a, *receiver)),
            ExprKind::Block { statements } => self.block(a, statements),
            ExprKind::When { subject_variable, branches, .. } => {
                let subj = subject_variable.map(|v| format!(" ({})", self.stmt(a, Stmt::Decl(v)))).unwrap_or_default();
                let mut s = format!("when{subj} {{\n");
                for b in branches {
                    let c = self.expr(a, b.condition);
                    let r = self.expr(a, b.result);
                    s.push_str(&self.indented(&format!("{c} -> {r}"), 1));
                    s.push('\n');
                }
                s.push('}');
                s
            }
            ExprKind::WhenSubject { .. } => "$subj$".into(),
            ExprKind::ElseIfTrue => "else".into(),
            ExprKind::Try { block, catches, finally } => {
                let mut s = format!("try {}", self.expr(a, *block));
                for c in catches {
                    let p = self.stmt(a, Stmt::Decl(c.parameter));
                    let b = self.expr(a, c.block);
                    let _ = write!(s, " catch ({p}) {b}");
                }
                if let Some(f) = finally {
                    let _ = write!(s, " finally {}", self.expr(a, *f));
                }
                s
            }
            ExprKind::While { label, condition, block } => {
                let l = label.map(|l| format!("{}@", l.name)).unwrap_or_default();
                format!("{l}while#{} ({}) {}", id.raw(), self.expr(a, *condition), self.expr(a, *block))
            }
            ExprKind::DoWhile { label, condition, block } => {
                let l = label.map(|l| format!("{}@", l.name)).unwrap_or_default();
                format!("{l}do#{} {} while ({})", id.raw(), self.expr(a, *block), self.expr(a, *condition))
            }
            ExprKind::Break { target } => format!("break{}", Self::loop_target(*target)),
            ExprKind::Continue { target } => format!("continue{}", Self::loop_target(*target)),
            ExprKind::Return { target, result } => format!("^{} {}", self.return_target(a, *target), self.expr(a, *result)),
            ExprKind::Throw { exception } => format!("throw {}", self.expr(a, *exception)),
            ExprKind::Assignment { lvalue, rvalue } => format!("{} = {}", self.expr(a, *lvalue), self.expr(a, *rvalue)),
            ExprKind::AugmentedAssignment { op, lhs, rhs } => format!("{} {} {}", self.expr(a, *lhs), aug(*op), self.expr(a, *rhs)),
            ExprKind::IndexedAccessAugmentedAssignment { op, lhs_get_call, rhs, .. } => {
                format!("<indexed>{} {} {}", self.expr(a, *lhs_get_call), aug(*op), self.expr(a, *rhs))
            }
            ExprKind::IncrementDecrement { is_prefix, operation_name, expression, .. } => {
                let x = self.expr(a, *expression);
                if *is_prefix {
                    format!("<{operation_name}-prefix>({x})")
                } else {
                    format!("<{operation_name}-postfix>({x})")
                }
            }
            ExprKind::TypeOperator { op, argument, type_ref } => {
                let o = match op {
                    TypeOperator::Is => "is",
                    TypeOperator::NotIs => "!is",
                    TypeOperator::As => "as",
                    TypeOperator::SafeAs => "as?",
                };
                format!("({} {o} {})", self.expr(a, *argument), self.type_ref(a, *type_ref))
            }
            ExprKind::Equality { op, left, right } => {
                let o = match op {
                    EqualityOperator::Eq => "==",
                    EqualityOperator::NotEq => "!=",
                    EqualityOperator::Identity => "===",
                    EqualityOperator::NotIdentity => "!==",
                };
                format!("({} {o} {})", self.expr(a, *left), self.expr(a, *right))
            }
            ExprKind::Comparison { op, compare_to_call } => {
                let o = match op {
                    ComparisonOperator::Lt => "<",
                    ComparisonOperator::Gt => ">",
                    ComparisonOperator::LtEq => "<=",
                    ComparisonOperator::GtEq => ">=",
                };
                format!("CMP({o}, {})", self.expr(a, *compare_to_call))
            }
            ExprKind::BooleanOperator { is_and, left, right } => {
                format!("({} {} {})", self.expr(a, *left), if *is_and { "&&" } else { "||" }, self.expr(a, *right))
            }
            ExprKind::Elvis { lhs, rhs } => format!("({} ?: {})", self.expr(a, *lhs), self.expr(a, *rhs)),
            ExprKind::SafeCall { receiver, selector, kind, .. } => {
                let op = if *kind == SafeCallKind::NullSafe { "?." } else { "!." };
                format!("{}{op}{{ {} }}", self.expr(a, *receiver), self.expr(a, *selector))
            }
            ExprKind::CheckedSafeCallSubject { .. } => "$subj$".into(),
            ExprKind::CheckNotNull { argument } => format!("{}!!", self.expr(a, *argument)),
            ExprKind::AnonymousFunction(d) => self.anonymous_function(a, *d),
            ExprKind::AnonymousObject(d) => {
                let saved = std::mem::take(&mut self.out);
                let saved_indent = self.indent;
                self.indent = 0;
                self.decl(a, *d);
                self.indent = saved_indent;
                let s = std::mem::replace(&mut self.out, saved);
                s.trim_end().to_string()
            }
            ExprKind::CallableReference { callee, explicit_receiver, has_question_mark_at_lhs, .. } => {
                let r = explicit_receiver.map(|x| self.expr(a, x)).unwrap_or_default();
                format!("{r}{}::{}", if *has_question_mark_at_lhs { "?" } else { "" }, self.reference(a, callee))
            }
            ExprKind::GetClass { argument } => format!("{}::class", self.expr(a, *argument)),
            ExprKind::ResolvedQualifier(q) => format!("Q|{}/{}|", q.package, q.class_id.map(|c| c.to_string()).unwrap_or_default()),
            ExprKind::SmartCast { original, smartcast_type, .. } => format!("SC<{smartcast_type:?}>({})", self.expr(a, *original)),
            ExprKind::VarargArguments { arguments, .. } => {
                let el: Vec<String> = arguments.iter().map(|x| self.expr(a, *x)).collect();
                format!("vararg({})", el.join(", "))
            }
            ExprKind::FunctionTypeConversion { expression, kind } => format!("<{kind:?}>({})", self.expr(a, *expression)),
            ExprKind::ResolvedReifiedParameterReference { param } => format!("R|{}|", param.name()),
            ExprKind::InaccessibleReceiver { bound } => format!("<inaccessible {bound:?}>"),
            ExprKind::IntegerLiteralOperatorCall { call } => self.expr(a, *call),
            ExprKind::CollectionLiteral { elements } => {
                let el: Vec<String> = elements.iter().map(|x| self.expr(a, *x)).collect();
                format!("[{}]", el.join(", "))
            }
            ExprKind::DelegatedConstructorCall { is_this, constructed_type, arguments, .. } => {
                let ty = self.type_ref(a, *constructed_type);
                let args = self.args(a, arguments);
                format!("{}<{ty}>({args})", if *is_this { "this" } else { "super" })
            }
            ExprKind::MultiDelegatedConstructorCall { calls } => {
                let c: Vec<String> = calls.iter().map(|x| self.expr(a, *x)).collect();
                format!("<multi>({})", c.join(", "))
            }
            ExprKind::AnnotationCall { use_site_target, type_ref, arguments, arguments_body, error, .. } => {
                let target = use_site_target.map(|t| format!("{t:?}:")).unwrap_or_default();
                let ty = self.type_ref(a, *type_ref);
                let ba = self.body_arena(*arguments_body);
                let args = self.args(ba, arguments);
                let err = error.as_ref().map(|d| format!("<ERROR {:?}>", d.kind)).unwrap_or_default();
                let args = if arguments.is_empty() { String::new() } else { format!("({args})") };
                format!("@{err}{target}{ty}{args}")
            }
            ExprKind::WrappedDelegate { expression, .. } => format!("<delegate>({})", self.expr(a, *expression)),
            ExprKind::DesugaredAssignmentValueReference { expression } => format!("<lvalue>({})", self.expr(a, *expression)),
            ExprKind::Unit => "Unit".into(),
            ExprKind::Stub => "<stub>".into(),
            ExprKind::QualifiedErrorAccess { receiver, selector, diagnostic } => {
                format!("<ERROR {}>({}.{})", diagnostic.message, self.expr(a, *receiver), self.expr(a, *selector))
            }
            ExprKind::Error { diagnostic, expression, non_expression } => {
                let inner = match (expression, non_expression) {
                    (Some(x), _) => format!(" {}", self.expr(a, *x)),
                    (None, Some(s)) => format!(" {}", self.stmt(a, *s)),
                    _ => String::new(),
                };
                format!("<ERROR {:?}: {}{inner}>", diagnostic.kind, diagnostic.message)
            }
        };
        let _ = a.body;
        format!("{anns}{s}{src}")
    }
}

fn aug(op: AugmentedOperator) -> &'static str {
    match op {
        AugmentedOperator::PlusAssign => "+=",
        AugmentedOperator::MinusAssign => "-=",
        AugmentedOperator::TimesAssign => "*=",
        AugmentedOperator::DivAssign => "/=",
        AugmentedOperator::RemAssign => "%=",
    }
}

fn render_symbol(s: ktrs_sema::hir::ResolvedSymbol) -> String {
    match s {
        ktrs_sema::hir::ResolvedSymbol::Callable(c) => {
            let id = c.data().id;
            match id.class {
                Some(cls) => format!("{cls}.{}", id.name),
                None => format!("{}/{}", id.package, id.name),
            }
        }
        ktrs_sema::hir::ResolvedSymbol::Class(c) => c.class_id().to_string(),
        ktrs_sema::hir::ResolvedSymbol::TypeParameter(p) => p.name().to_string(),
    }
}
