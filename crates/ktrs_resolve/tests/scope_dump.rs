//! Conformance of member scopes against the `// SCOPE_DUMP` tests of compiler/testData/diagnostics
//! (`FirScopeDumpHandler`, expected output in `<test>.overrides.txt`) of the Kotlin checkout
//! (`KOTLIN_REPO`, default `~/repos/src/github.com/JetBrains/kotlin`). Reports the number of
//! dumped classes that match exactly; mismatches go to `$KTRS_CONFORMANCE_OUT` when set.
//!
//! `cargo test --release -p ktrs_resolve --test scope_dump -- --ignored --nocapture`

use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;

use ktrs_conformance::parse_test;
use ktrs_resolve::harness::{build, stdlib_jar, MemoryModule};
use ktrs_resolve::library::render::render_type;
use ktrs_resolve::member_scopes::resolver_env::{run_status, scope_sessions};
use ktrs_resolve::member_scopes::{
    process_direct_overridden_with_base_scope, OverriddenKind, ProcessorAction, ScopeRef, ScopeSession,
};
use ktrs_resolve::session::LanguageVersionSettings;
use ktrs_sema::hir::{Modality, Visibility};
use ktrs_sema::name::{ClassId, FqName, Name};
use ktrs_sema::symbols::{status_flags as sf, CallableKind, CallableSymbol, Origin, SyntheticKind};
use ktrs_sema::types::TypeId;

fn kotlin_repo() -> PathBuf {
    std::env::var_os("KOTLIN_REPO")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(&std::env::var_os("HOME").expect("HOME")).join("repos/src/github.com/JetBrains/kotlin"))
}

fn type_ref(t: TypeId) -> String {
    format!("R|{}|", render_type(t))
}

fn origin(s: CallableSymbol) -> &'static str {
    match s.data().origin {
        Origin::Source { .. } | Origin::Local { .. } => "Source",
        Origin::Library { .. } | Origin::BuiltIns => "Library",
        Origin::Java { .. } => "Java(Library)",
        Origin::JavaSource { .. } => "Java(Source)",
        Origin::Synthetic { kind, .. } => match kind {
            SyntheticKind::FakeOverride => "SubstitutionOverride(DeclarationSite)",
            SyntheticKind::SubstitutionOverrideCallSite => "SubstitutionOverride(CallSite)",
            SyntheticKind::IntersectionOverride => "IntersectionOverride",
            SyntheticKind::Delegated => "Delegated",
            SyntheticKind::DataClassMember => "Synthetic(DataClassMember)",
            SyntheticKind::InlineClassMember => "Synthetic(InlineClassMember)",
            _ => "Synthetic",
        },
        Origin::Plugin { .. } => "Plugin",
    }
}

/// `FirRenderer.noAnnotationBodiesAccessorAndArguments()` of a callable.
fn render(s: CallableSymbol) -> String {
    let d = s.data();
    let st = d.status.get().copied();
    let mut out = String::new();
    if let Some(st) = st {
        out.push_str(match st.visibility {
            Visibility::Public => "public ",
            Visibility::Protected => "protected ",
            Visibility::Internal => "internal ",
            Visibility::Private => "private ",
            Visibility::Local => "local ",
            _ => "unknown ",
        });
        out.push_str(match st.modality {
            Modality::Final => "final ",
            Modality::Open => "open ",
            Modality::Abstract => "abstract ",
            Modality::Sealed => "sealed ",
        });
        for (f, w) in [
            (sf::EXPECT, "expect"),
            (sf::ACTUAL, "actual"),
            (sf::EXTERNAL, "external"),
            (sf::OVERRIDE, "override"),
            (sf::STATIC, "static"),
            (sf::INLINE, "inline"),
            (sf::OPERATOR, "operator"),
            (sf::INFIX, "infix"),
            (sf::TAILREC, "tailrec"),
            (sf::SUSPEND, "suspend"),
            (sf::CONST, "const"),
            (sf::LATEINIT, "lateinit"),
        ] {
            if st.has(f) {
                out.push_str(w);
                out.push(' ');
            }
        }
    }
    let is_var = st.is_some_and(|s| s.has(sf::IS_VAR));
    out.push_str(match d.kind {
        CallableKind::Function => "fun ",
        CallableKind::Property | CallableKind::Field if is_var => "var ",
        CallableKind::Property | CallableKind::Field => "val ",
        _ => "",
    });
    if !d.type_parameters.is_empty() {
        let tps: Vec<String> = d
            .type_parameters
            .iter()
            .map(|p| {
                let mut s = p.name().as_str().to_string();
                let bounds: Vec<String> = p.data().bounds.get().map(|b| b.iter().map(|t| type_ref(*t)).collect()).unwrap_or_default();
                if !bounds.is_empty() && (bounds.len() != 1 || bounds[0] != "R|kotlin/Any?|") {
                    s.push_str(" : ");
                    s.push_str(&bounds.join(", "));
                }
                s
            })
            .collect();
        out.push_str(&format!("<{}> ", tps.join(", ")));
    }
    let sig = d.signature.get();
    if let Some(r) = sig.and_then(|s| s.receiver) {
        out.push_str(&type_ref(r));
        out.push('.');
    }
    out.push_str(d.id.name.as_str());
    if d.kind == CallableKind::Function {
        let params: Vec<String> = sig
            .map(|s| {
                s.value_parameters
                    .iter()
                    .map(|p| format!("{}{}: {}", if p.vararg_element.is_some() { "vararg " } else { "" }, p.name, type_ref(p.ty)))
                    .collect()
            })
            .unwrap_or_default();
        out.push_str(&format!("({})", params.join(", ")));
    }
    match d.return_type.get() {
        Some(t) => out.push_str(&format!(": {}", type_ref(*t))),
        None => out.push_str(": <implicit>"),
    }
    out
}

struct Counter(FxHashMap<CallableSymbol, usize>);

impl Counter {
    fn id(&mut self, s: CallableSymbol) -> usize {
        let n = self.0.len();
        *self.0.entry(s).or_insert(n)
    }
}

fn dump_member(out: &mut String, s: CallableSymbol, scope: ScopeRef, kind: Option<OverriddenKind>, indent: usize, counter: &mut Counter) {
    let id = counter.id(s);
    out.push_str(&format!("{}[{}]: {} from {} [id: {id}]\n", "  ".repeat(indent), origin(s), render(s), scope.describe()));
    let Some(kind) = kind else { return };
    if kind == OverriddenKind::Property && s.kind() != CallableKind::Property {
        return;
    }
    let mut children = Vec::new();
    process_direct_overridden_with_base_scope(scope, kind, s, &mut |o, base| {
        children.push((o, base));
        ProcessorAction::Next
    });
    for (o, base) in children {
        dump_member(out, o, base, Some(kind), indent + 1, counter);
    }
}

fn dump_class(ss: &'static ScopeSession, fq: &str, names: &[String]) -> Option<String> {
    let mut parts: Vec<&str> = fq.split('.').collect();
    let class = parts.pop()?;
    let package = FqName::from_segments(parts.iter().map(|p| Name::identifier(p)));
    let mut segs = class.split('$');
    let mut id = ClassId::top_level(package, Name::identifier(segs.next()?));
    for n in segs {
        id = id.nested(Name::identifier(n));
    }
    let symbol = ss.env.class_symbol(id)?;
    let scope = ss.unsubstituted_scope(symbol);
    let mut out = format!("{fq}: \n");
    let names: Vec<Name> = if names.is_empty() {
        let mut v: Vec<Name> = scope.callable_names().iter().copied().collect();
        v.sort_by_key(|n| n.as_str());
        v
    } else {
        names.iter().map(|n| Name::identifier(n)).collect()
    };
    for name in names {
        let mut fs = Vec::new();
        scope.process_functions_by_name(name, &mut |s| fs.push(s));
        for f in fs {
            dump_member(&mut out, f, scope, Some(OverriddenKind::Function), 1, &mut Counter(FxHashMap::default()));
        }
        let mut ps = Vec::new();
        scope.process_properties_by_name(name, &mut |s| ps.push(s));
        for p in ps {
            dump_member(&mut out, p, scope, Some(OverriddenKind::Property), 1, &mut Counter(FxHashMap::default()));
        }
    }
    out.push('\n');
    Some(out)
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            collect(&p, out);
        } else if p.extension().is_some_and(|e| e == "kt") && !p.to_string_lossy().ends_with(".fir.kt") {
            out.push(p);
        }
    }
}

#[test]
#[ignore]
fn scope_dump_conformance() {
    let Some(stdlib) = stdlib_jar() else {
        eprintln!("skip: kotlin-stdlib missing");
        return;
    };
    let root = kotlin_repo().join("compiler/testData/diagnostics");
    let mut files = Vec::new();
    collect(&root, &mut files);
    let (mut classes, mut matched, mut skipped, mut panicked) = (0, 0, 0, 0);
    let mut report = String::new();
    for path in files {
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if !text.contains("// SCOPE_DUMP:") {
            continue;
        }
        let expected_path = path.with_extension("overrides.txt");
        let Ok(expected) = std::fs::read_to_string(&expected_path) else { continue };
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let Ok(case) = parse_test(&text, &name) else { continue };
        if case.files.iter().any(|f| !f.name.ends_with(".kt")) || text.contains("java.") || !case.modules.is_empty() || case.has_directive("LANGUAGE") {
            skipped += 1;
            report.push_str(&format!("SKIP {} (Java, modules or language features)\n", path.display()));
            continue;
        }
        let module = MemoryModule {
            name: "main".into(),
            files: case.files.iter().map(|f| (f.name.clone(), f.text.clone())).collect(),
            dependencies: Vec::new(),
            friends: Vec::new(),
            language: LanguageVersionSettings::default(),
        };
        let dumps: Vec<(String, Vec<String>)> = case
            .directives
            .iter()
            .filter(|(d, _)| d == "SCOPE_DUMP")
            .flat_map(|(_, v)| v.split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>())
            .filter(|s| !s.is_empty())
            .map(|s| match s.split_once(':') {
                Some((c, n)) => (c.to_string(), n.split(';').map(str::to_string).collect()),
                None => (s, Vec::new()),
            })
            .collect();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let project: &'static _ = Box::leak(Box::new(build(&[module], std::slice::from_ref(&stdlib))));
            project.run_header_phases();
            let sessions = scope_sessions(&project.resolver);
            run_status(&project.resolver, &sessions);
            dumps.iter().map(|(c, n)| dump_class(sessions[0], c, n).unwrap_or_else(|| format!("{c}: <not found>\n"))).collect::<Vec<String>>()
        }));
        let actual = match result {
            Ok(a) => a,
            Err(e) => {
                panicked += 1;
                let msg = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
                report.push_str(&format!("PANIC {}: {msg}\n", path.display()));
                continue;
            }
        };
        // Blocks are printed in directive order, separated by blank lines.
        let norm = |s: &str| s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string();
        let expected_blocks: Vec<String> = expected.split("\n\n").map(norm).filter(|b| !b.is_empty()).collect();
        for (i, a) in actual.iter().enumerate() {
            classes += 1;
            let exp = expected_blocks.get(i).map(String::as_str).unwrap_or("<none>");
            if exp == norm(a) {
                matched += 1;
            } else {
                report.push_str(&format!("MISMATCH {}\n--- expected\n{exp}\n--- actual\n{a}\n", path.display()));
            }
        }
    }
    println!("SCOPE_DUMP classes {classes}, matched {matched} ({:.1}%), tests skipped {skipped}, panicked {panicked}", 100.0 * matched as f64 / classes.max(1) as f64);
    if let Some(out) = std::env::var_os("KTRS_CONFORMANCE_OUT") {
        std::fs::write(out, report).expect("write report");
    }
}
