//! Dump of the lint semantic model (`ktrs_semantic::SemanticBackend` of
//! `ktrs_resolve::semantic::FileSemantic`) for every node of a file: compared with the Go port
//! (go/internal/oracle/semantic.go writes the same format).

use std::collections::BTreeSet;
use std::fmt::Write;

use ktrs_resolve::harness::{build, MemoryModule};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_semantic::{AnnotationInfo, CallInfo, ConstantValue, ReceiverOwner, SemanticBackend, SymbolHandle, TypeHandle, TypeKind};
use ktrs_syntax::NodeId;

struct Dumper<'a> {
    b: &'a dyn SemanticBackend,
    /// Symbols met by the node queries, expanded in the symbol table.
    symbols: Vec<SymbolHandle>,
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n")
}

impl Dumper<'_> {
    fn ty(&self, t: TypeHandle) -> String {
        let b = self.b;
        let tag = match b.type_kind(t) {
            TypeKind::Class { .. } => "class",
            TypeKind::TypeParameter { .. } => "param",
            TypeKind::Flexible { .. } => "flexible",
            TypeKind::DefinitelyNotNull { .. } => "dnn",
            TypeKind::Intersection(_) => "intersection",
            TypeKind::Error => "error",
            TypeKind::Other => "other",
        };
        let abbr = b.type_abbreviation(t).map_or("-".to_owned(), |a| b.render_type(a));
        let class = b.type_class(t).map_or("-".to_owned(), |c| self.key(c));
        format!("{}|{tag}|{}|{abbr}|{class}", b.render_type(t), b.can_be_null(t) as u8)
    }

    fn key(&self, s: SymbolHandle) -> String {
        let info = self.b.symbol_info(s);
        format!("{:?}:{}", info.kind, info.id)
    }

    fn sym(&mut self, s: SymbolHandle) -> String {
        if !self.symbols.contains(&s) {
            self.symbols.push(s);
        }
        self.key(s)
    }

    fn owner(&mut self, o: ReceiverOwner) -> String {
        let (k, s) = match o {
            ReceiverOwner::Class(s) => ("class", s),
            ReceiverOwner::ExtensionReceiverOf(s) => ("ext", s),
            ReceiverOwner::ContextParameterOf(s) => ("ctx", s),
        };
        format!("{k}:{}", self.sym(s))
    }

    fn call(&mut self, c: &CallInfo) -> String {
        let b = self.b;
        let opt = |t: Option<TypeHandle>| t.map_or("-".to_owned(), |t| b.render_type(t));
        let args: Vec<String> = c.arguments.iter().map(|a| format!("{}:{}:{}", a.node.0, a.parameter, a.is_spread as u8)).collect();
        let targs: Vec<String> = c.type_arguments.iter().map(|t| b.render_type(*t)).collect();
        let implicit = match c.implicit_receiver {
            Some(o) => self.owner(o),
            None => "-".to_owned(),
        };
        format!(
            "{:?} {} @{} recv={} disp={} ext={} args=[{}] targs=[{}] invoke={} ret={} implicit={}",
            c.kind,
            self.sym(c.symbol),
            c.node.0,
            c.explicit_receiver.map_or("-".to_owned(), |n| n.0.to_string()),
            opt(c.dispatch_receiver),
            opt(c.extension_receiver),
            args.join(","),
            targs.join(","),
            c.is_implicit_invoke as u8,
            opt(c.return_type),
            implicit
        )
    }

    fn constant(&self, v: &ConstantValue) -> String {
        match v {
            ConstantValue::Bool(b) => format!("{b}"),
            ConstantValue::Char(c) => format!("'{}'", *c as u32),
            ConstantValue::Int(i) => format!("{i}"),
            ConstantValue::UInt(u) => format!("{u}u"),
            ConstantValue::Float(f) => format!("{f:?}f"),
            ConstantValue::String(s) => format!("\"{}\"", esc(s)),
            ConstantValue::Null => "null".to_owned(),
            ConstantValue::Enum(c, n) => format!("{c}.{n}"),
            ConstantValue::Class(t) => format!("{}::class", self.b.render_type(*t)),
            ConstantValue::Annotation(a) => self.annotation(a),
            ConstantValue::Array(items) => format!("[{}]", items.iter().map(|x| self.constant(x)).collect::<Vec<_>>().join(",")),
        }
    }

    fn annotation(&self, a: &AnnotationInfo) -> String {
        let args: Vec<String> = a.arguments.iter().map(|(n, v)| format!("{n}={}", self.constant(v))).collect();
        format!("@{}({})", a.fq_name, args.join(","))
    }

    fn symbol_details(&self, s: SymbolHandle) -> String {
        let b = self.b;
        let i = b.symbol_info(s);
        let m = i.modifiers;
        let mods: String = [
            m.is_override, m.is_suspend, m.is_inline, m.is_operator, m.is_infix, m.is_data, m.is_var, m.is_const, m.is_lateinit, m.is_inner,
            m.is_companion, m.is_external, m.is_expect, m.is_actual, m.is_value, m.is_fun_interface, m.is_static, m.is_vararg,
        ]
        .iter()
        .map(|x| if *x { '1' } else { '0' })
        .collect();
        let opt = |t: Option<TypeHandle>| t.map_or("-".to_owned(), |t| b.render_type(t));
        let params: Vec<String> = b
            .value_parameters(s)
            .iter()
            .map(|p| {
                format!(
                    "{}:{}:{}:{}{}{}:{}",
                    p.name,
                    b.render_type(p.ty),
                    opt(p.vararg_element),
                    p.has_default_value as u8,
                    p.is_noinline as u8,
                    p.is_crossinline as u8,
                    p.symbol.map_or("-".to_owned(), |x| self.key(x))
                )
            })
            .collect();
        let tparams: Vec<String> = b.type_parameters(s).iter().map(|p| self.key(*p)).collect();
        let annotations: Vec<String> = b.annotations(s).iter().map(|a| self.annotation(a)).collect();
        let overridden: Vec<String> = b.overridden(s).iter().map(|x| self.key(*x)).collect();
        let supertypes: Vec<String> = b.supertypes(s).iter().map(|t| b.render_type(*t)).collect();
        let accessors = format!(
            "{}/{}",
            b.property_accessor(s, false).map_or("-".to_owned(), |x| self.key(x)),
            b.property_accessor(s, true).map_or("-".to_owned(), |x| self.key(x))
        );
        let members: Vec<String> = b.declared_members(s).iter().map(|x| self.key(*x)).collect();
        let scope: Vec<String> = b.member_scope_callables(s).iter().map(|x| self.key(*x)).collect();
        format!(
            "s {} name={} fq={} containing={} origin={:?} vis={:?} modality={:?} mods={mods} ext={} stable={} local={} kind={:?} fqn={} visq={:?} \
             params=[{}] ret={} recv={} tparams=[{}] ann=[{}] overridden=[{}] supertypes=[{}] accessors={accessors} decl={} members=[{}] scope=[{}]",
            self.key(s),
            i.name,
            i.fq_name,
            i.containing_class.as_deref().unwrap_or("-"),
            i.origin,
            i.visibility,
            i.modality,
            i.is_extension as u8,
            i.has_stable_parameter_names as u8,
            i.is_local as u8,
            b.symbol_kind(s),
            b.symbol_fq_name(s),
            b.symbol_visibility(s),
            params.join(","),
            opt(b.return_type(s)),
            opt(b.receiver_type(s)),
            tparams.join(","),
            annotations.join(","),
            overridden.join(","),
            supertypes.join(","),
            b.declaration_node(s).map_or("-".to_owned(), |n| n.0.to_string()),
            members.join(","),
            scope.join(",")
        )
    }
}

/// The dump of one resolved file.
pub fn dump(tree: &ktrs_syntax::SyntaxTree, b: &dyn SemanticBackend) -> String {
    let mut d = Dumper { b, symbols: Vec::new() };
    let mut out = String::new();
    for i in 0..tree.len() as u32 {
        let n = NodeId(i);
        let mut parts: Vec<String> = Vec::new();
        if let Some(t) = b.expression_type(n) {
            parts.push(format!("ty {}", d.ty(t)));
        }
        if let Some(c) = b.call(n) {
            parts.push(format!("call {}", d.call(&c)));
        }
        if let Some(s) = b.reference(n) {
            parts.push(format!("ref {}", d.sym(s)));
        }
        if let Some(s) = b.declaration(n) {
            parts.push(format!("decl {}", d.sym(s)));
        }
        if let Some(sc) = b.smart_cast(n) {
            parts.push(format!("sc {} -> {} {}", b.render_type(sc.original_type), b.render_type(sc.smart_cast_type), sc.is_stable as u8));
        }
        if let Some(o) = b.this_owner(n) {
            parts.push(format!("this {}", d.owner(o)));
        }
        if b.is_exhaustive_when(n) {
            parts.push("exhaustive".to_owned());
        }
        if let Some(t) = b.type_reference(n) {
            parts.push(format!("tref {}", d.ty(t)));
        }
        if b.is_package_reference(n) {
            parts.push("package".to_owned());
        }
        let fors: Vec<String> = b.for_loop_calls(n).iter().map(|c| d.call(c)).collect();
        if !fors.is_empty() {
            parts.push(format!("for [{}]", fors.join(" | ")));
        }
        let delegates: Vec<String> = b.property_delegate_calls(n).iter().map(|c| d.call(c)).collect();
        if !delegates.is_empty() {
            parts.push(format!("delegate [{}]", delegates.join(" | ")));
        }
        if !parts.is_empty() {
            let _ = writeln!(out, "n {i} {:?}: {}", tree.kind(n), parts.join("; "));
        }
    }
    let details: BTreeSet<String> = d.symbols.iter().map(|s| d.symbol_details(*s)).collect();
    for s in details {
        let _ = writeln!(out, "{s}");
    }
    for x in b.diagnostics() {
        let _ = writeln!(out, "d {} {} {} @{} [{}] {}", x.factory, x.start, x.end, x.node.0, x.args.iter().map(|a| esc(a)).collect::<Vec<_>>().join("|"), esc(&x.message));
    }
    let _ = writeln!(out, "explicitApi {}", b.explicit_api_mode_active() as u8);
    out
}

/// `semantic <classpath-list> <files-list>`: each file resolved on its own (like `checks`).
pub fn semantic(classpath: &[String], files: &[String]) -> Result<String, String> {
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let project = build(&[module], &cp).resolve_all();
            let header: Vec<_> = project.diagnostics.iter().filter(|(d, _)| d.file.raw() == 0).map(|(d, _)| d.clone()).collect();
            let tree = &project.trees[0];
            ktrs_resolve::body::pipeline::with_big_stacks(|| {
                let semantic = ktrs_resolve::semantic::FileSemantic::new(project.phase, ktrs_sema::hir::FileId::new(0), tree, header);
                dump(tree, &semantic)
            })
        }));
        match result {
            Ok(s) => out.push_str(&s),
            Err(_) => out.push_str("panic\n"),
        }
    }
    Ok(out)
}

/// `typed-lint <config.yml> <classpath-list> <files-list>`: each file resolved on its own and
/// linted with type resolution by every rule (`ktrs lint`'s config layering over `config.yml`),
/// in the text report format.
pub fn typed_lint(config: &str, classpath: &[String], files: &[String], rules: Option<&str>) -> Result<String, String> {
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let text = std::fs::read_to_string(config).map_err(|e| format!("{config}: {e}"))?;
    let user = ktrs_lint::Config::from_yaml_str(&text).map_err(|e| e.to_string())?;
    let providers = ktrs_lint::rules::all();
    let config = ktrs_lint::default_config::effective_config(Some(user), true, &providers);
    let mut engine = ktrs_lint::Engine::with_type_resolution(&providers, &config, std::path::Path::new("/")).map_err(|e| e.to_string())?;
    if let Some(rules) = rules {
        let custom = ktrs_lint::custom::load(std::path::Path::new(rules))?;
        engine.add_custom_rules(&custom, &config).map_err(|e| e.0)?;
    }
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let project = build(&[module], &cp).resolve_all();
            let header: Vec<_> = project.diagnostics.iter().filter(|(d, _)| d.file.raw() == 0).map(|(d, _)| d.clone()).collect();
            let tree = &project.trees[0];
            let mut issues = ktrs_resolve::body::pipeline::with_big_stacks(|| {
                let semantic = ktrs_resolve::semantic::FileSemantic::new(project.phase, ktrs_sema::hir::FileId::new(0), tree, header)
                    .with_source_trees(|id| project.trees.get(id as usize));
                engine.lint_with_semantic(f, tree, Some(&semantic))
            });
            issues.sort_by(|a, b| (a.finding.start, a.finding.rule, &a.finding.message).cmp(&(b.finding.start, b.finding.rule, &b.finding.message)));
            ktrs_lint::report::text(&issues)
        }));
        match result {
            Ok(s) => out.push_str(&s),
            Err(_) => out.push_str("panic\n"),
        }
    }
    Ok(out)
}
