//! Member scope dumps for the Go rewrite's differential tests (`ktrs_resolve::member_scopes`):
//! the use-site member scope of library and Java classes over a library session, every member by
//! name with its direct overridden members, the constructors and (Java classes) the static
//! scope. `go/internal/oracle/memberscopes.go` prints the same form.
//!
//! The query list has one `class <id>` per line.

use ktrs_resolve::java::provider::LibrarySession;
use ktrs_resolve::java::session::{JavaLanguageSettings, JavaSession, LibraryJavaSession};
use ktrs_resolve::library::render::{render_callable, render_type};
use ktrs_resolve::library::LibraryOptions;
use ktrs_resolve::member_scopes::session::ScopeSession;
use ktrs_resolve::member_scopes::{
    get_direct_overridden_members_with_base_scope, ScopeEnv, ScopeRef,
};
use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::name::{ClassId, Name};
use ktrs_sema::symbols::{CallableSymbol, ClassSymbol, Origin, SessionId};
use ktrs_sema::typesystem::supertypes_cache::CorrespondingSupertypesCache;
use ktrs_sema::typesystem::{ClassInfo, LanguageFeature, LanguageVersion, TypeEnv};
use ktrs_sema::types::{TypeId, TypeParamId};
use std::sync::Arc;

/// The library session as a scope environment.
struct LibScopeEnv {
    s: &'static LibraryJavaSession,
}

impl TypeEnv for LibScopeEnv {
    fn class_info(&self, class: ClassId) -> Option<ClassInfo> {
        self.s.class_info(class)
    }
    fn class_type_parameters(&self, class: ClassId) -> &'static [TypeParamId] {
        self.s.class_type_parameters(class)
    }
    fn class_supertypes(&self, class: ClassId) -> Option<&'static [TypeId]> {
        self.s.class_supertypes(class)
    }
    fn expand_type_alias(&self, ty: TypeId) -> Option<TypeId> {
        self.s.expand_type_alias(ty)
    }
    fn type_parameter_bounds(&self, param: TypeParamId) -> &'static [TypeId] {
        self.s.type_parameter_bounds(param)
    }
    fn supports_feature(&self, feature: LanguageFeature) -> bool {
        self.s.supports_feature(feature)
    }
    fn corresponding_supertypes_cache(&self) -> &CorrespondingSupertypesCache {
        self.s.corresponding_supertypes_cache()
    }
}

impl ScopeEnv for LibScopeEnv {
    fn session_id(&self) -> SessionId {
        SessionId(1)
    }
    fn class_symbol(&self, id: ClassId) -> Option<ClassSymbol> {
        self.s.class_symbol(id)
    }
    fn hir_file(&self, _session: SessionId, _file: FileId) -> Option<&HirFile> {
        None
    }
    fn language_version(&self) -> LanguageVersion {
        LanguageVersion::LATEST_STABLE
    }
}

pub struct Scopes {
    _session: LibrarySession,
    env: &'static LibScopeEnv,
    ss: &'static ScopeSession,
}

pub fn scopes(roots: &[String]) -> Scopes {
    let classpath = Arc::new(Classpath::new(roots.iter().map(std::path::PathBuf::from), ClasspathOptions::default()));
    let session = LibrarySession::new(classpath, None, LibraryOptions::default(), JavaLanguageSettings::default(), Vec::new());
    let env: &'static LibScopeEnv = Box::leak(Box::new(LibScopeEnv { s: session.session }));
    let ss = ScopeSession::new(env);
    Scopes { _session: session, env, ss }
}

fn origin_tag(o: Origin) -> String {
    match o {
        Origin::Source { .. } => "source".into(),
        Origin::Local { .. } => "local".into(),
        Origin::Library { .. } => "library".into(),
        Origin::Java { .. } => "java".into(),
        Origin::JavaSource { .. } => "java-source".into(),
        Origin::BuiltIns => "builtins".into(),
        Origin::Synthetic { kind, .. } => format!("synthetic:{kind:?}"),
        Origin::Plugin { .. } => "plugin".into(),
    }
}

/// One line identifying a symbol: origin, id, dispatch receiver type, hidden markers.
fn tag(s: CallableSymbol) -> String {
    let d = s.data();
    let id = match d.id.class {
        Some(c) => format!("{}.{}", c.as_string(), d.id.name),
        None => format!("{}/{}", d.id.package.as_slash_str(), d.id.name),
    };
    let mut out = format!("{} {id}", origin_tag(d.origin));
    if let Some(t) = d.dispatch_receiver_type {
        out.push_str(&format!(" dispatch={}", render_type(t)));
    }
    if ktrs_resolve::java::special::is_hidden_to_overcome_signature_clash(s) {
        out.push_str(" hidden");
    }
    if let Some(st) = ktrs_resolve::java::mapped::hidden_everywhere_beside_super_calls_status(s) {
        out.push_str(&format!(" jdk={st:?}"));
    }
    out
}

fn sorted(names: &rustc_hash::FxHashSet<Name>) -> Vec<Name> {
    let mut v: Vec<Name> = names.iter().copied().collect();
    v.sort_by(|a, b| a.as_str().cmp(b.as_str()));
    v
}

fn member_into(scope: ScopeRef, kind: &str, s: CallableSymbol, out: &mut String) {
    out.push_str(&format!("{kind} {}\n", tag(s)));
    out.push_str(&render_callable(s));
    for o in get_direct_overridden_members_with_base_scope(scope, s) {
        out.push_str(&format!("  overrides {} in {}\n", tag(o.member), o.base_scope.describe()));
    }
}

pub fn dump(p: &Scopes, queries: &[String]) -> String {
    let mut out = String::new();
    for q in queries {
        let Some(id) = q.strip_prefix("class ") else {
            out.push_str(&format!("== bad query {q}\n"));
            continue;
        };
        out.push_str(&format!("== class {id}\n"));
        let Some(c) = p.env.class_symbol(ClassId::from_string(id)) else {
            out.push_str("absent\n");
            continue;
        };
        let scope = p.ss.unsubstituted_scope(c);
        out.push_str(&format!("scope {}\n", scope.describe()));
        for n in sorted(scope.callable_names()) {
            let mut fs = Vec::new();
            scope.process_functions_by_name(n, &mut |s| fs.push(s));
            let mut ps = Vec::new();
            scope.process_properties_by_name(n, &mut |s| ps.push(s));
            for s in fs {
                member_into(scope, "fun", s, &mut out);
            }
            for s in ps {
                member_into(scope, "prop", s, &mut out);
            }
        }
        scope.process_declared_constructors(&mut |s| {
            out.push_str(&format!("ctor {}\n", tag(s)));
            out.push_str(&render_callable(s));
        });
        if let Some(info) = ktrs_resolve::java::sam::SamResolver::new(p.ss).resolve_function_type_if_sam_interface(c) {
            out.push_str(&format!("sam {} {}\n", tag(info.symbol), render_type(info.function_type)));
        }
        {
            use ktrs_resolve::member_scopes::{ContainingNamesAwareScope, FirScope};
            let synthetic = ktrs_resolve::java::synthetic::SyntheticPropertiesScope::new(p.env, scope, ktrs_resolve::java::facade::default_type(c), false);
            for n in sorted(synthetic.callable_names()) {
                synthetic.process_properties_by_name(n, &mut |s| {
                    out.push_str(&format!("synthetic {}\n", tag(s)));
                    out.push_str(&render_callable(s));
                    if let Some(a) = s.data().accessors.get() {
                        let accessor = |x: Option<CallableSymbol>| x.map_or("-".to_string(), tag);
                        out.push_str(&format!("  getter {}\n  setter {}\n", accessor(a.getter), accessor(a.setter)));
                    }
                });
            }
        }
        if let Some(st) = ktrs_resolve::java::scopes::java_static_callable_member_scope(p.ss, c) {
            for n in sorted(st.callable_names()) {
                st.process_functions_by_name(n, &mut |s| {
                    out.push_str(&format!("static fun {}\n", tag(s)));
                    out.push_str(&render_callable(s));
                });
                st.process_properties_by_name(n, &mut |s| {
                    out.push_str(&format!("static prop {}\n", tag(s)));
                    out.push_str(&render_callable(s));
                });
            }
        }
    }
    out
}

/// Builds the scopes of every queried class and processes every name; the number of members.
pub fn load_all(roots: &[String], queries: &[String]) -> usize {
    let p = scopes(roots);
    let mut n = 0;
    for q in queries {
        let Some(id) = q.strip_prefix("class ") else { continue };
        let Some(c) = p.env.class_symbol(ClassId::from_string(id)) else { continue };
        let scope = p.ss.unsubstituted_scope(c);
        for name in scope.callable_names().iter().copied().collect::<Vec<_>>() {
            scope.process_functions_by_name(name, &mut |_| n += 1);
            scope.process_properties_by_name(name, &mut |_| n += 1);
        }
    }
    n
}

// ----------------------------------------------------------------------------- header diagnostics

/// Header-phase diagnostics (`ktrs_resolve::harness`, `run_header_phases`) of each listed Kotlin
/// file as a single-file module over the classpath: `== <file>` then one line per diagnostic
/// (`factory start end severity [arg|arg]`, ranges on the PSI view, `-` without source; `\\` and
/// newlines of arguments escaped).
pub fn header_diagnostics(classpath: &[String], files: &[String]) -> Result<String, String> {
    use ktrs_resolve::harness::{build, MemoryModule};
    use ktrs_resolve::session::LanguageVersionSettings;
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let p = build(&[module], &cp);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| p.run_header_phases()));
        match result {
            Ok(diags) => {
                for (d, range) in diags {
                    let range = match range {
                        Some((s, e)) => format!("{s} {e}"),
                        None => "- -".into(),
                    };
                    let args: Vec<String> = d.args.iter().map(|a| a.replace('\\', "\\\\").replace('\n', "\\n")).collect();
                    out.push_str(&format!("{} {range} {:?} [{}]\n", d.factory, d.severity, args.join("|")));
                }
            }
            Err(_) => out.push_str("panic\n"),
        }
    }
    Ok(out)
}

// ----------------------------------------------------------------------------- statuses

/// Statuses after the header phases and STATUS (`member_scopes::resolver_env::run_status`) of
/// each listed Kotlin file as a single-file module: `== <file>` then one line per non-local
/// declaration with a class or callable symbol, in declaration order:
/// `<decl> <visibility> <modality> <flags>` (enum indices, flags in hex, `-` when unresolved),
/// followed by `<decl>.get` / `.set` / `.field` lines for property accessors; `panic` when a
/// phase panicked.
pub fn statuses(classpath: &[String], files: &[String]) -> Result<String, String> {
    use ktrs_resolve::harness::{build, MemoryModule};
    use ktrs_resolve::member_scopes::resolver_env::{run_status, scope_sessions};
    use ktrs_resolve::session::LanguageVersionSettings;
    use ktrs_resolve::source_provider::DeclSymbol;
    use ktrs_sema::symbols::Status;
    fn st(s: Option<&Status>) -> String {
        match s {
            Some(s) => format!("{} {} {:x}", s.visibility as u8, s.modality as u8, s.flags),
            None => "-".into(),
        }
    }
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let r: &'static ktrs_resolve::session::Resolver = Box::leak(Box::new(build(&[module], &cp).resolver));
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ktrs_resolve::phases::run_header_phases_sequential(r);
            run_status(r, &scope_sessions(r));
        }));
        if result.is_err() {
            out.push_str("panic\n");
            continue;
        }
        for s in &r.sessions {
            for syms in &s.sources.file_symbols {
                for (i, d) in syms.decl_symbols.iter().enumerate() {
                    match d {
                        Some(DeclSymbol::Class(c)) => out.push_str(&format!("{i} {}\n", st(c.data().status.get()))),
                        Some(DeclSymbol::Callable(c)) => {
                            out.push_str(&format!("{i} {}\n", st(c.data().status.get())));
                            if let Some(a) = c.data().accessors.get() {
                                for (tag, x) in [("get", a.getter), ("set", a.setter), ("field", a.backing_field)] {
                                    if let Some(x) = x {
                                        out.push_str(&format!("{i}.{tag} {}\n", st(x.data().status.get())));
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(out)
}

// ----------------------------------------------------------------------------- header checkers

/// The JVM checkers' raw output (`checkers::check_file` without resolved bodies, before
/// severities and `@Suppress`) after the header phases and STATUS, of each listed Kotlin file
/// as a single-file module: `== <file>` then the diagnostics as in `header-diagnostics`, sorted;
/// `panic` when a phase or checker panicked.
pub fn header_checkers(classpath: &[String], files: &[String]) -> Result<String, String> {
    use ktrs_resolve::checkers::context::NoBodies;
    use ktrs_resolve::checkers::factory::DiagnosticSettings;
    use ktrs_resolve::checkers::registry::Checkers;
    use ktrs_resolve::checkers::{check_file, FileInput};
    use ktrs_resolve::harness::{build, MemoryModule};
    use ktrs_resolve::member_scopes::resolver_env::{run_status, scope_sessions};
    use ktrs_resolve::session::LanguageVersionSettings;
    let cp: Vec<std::path::PathBuf> = classpath.iter().map(std::path::PathBuf::from).collect();
    let settings = DiagnosticSettings::default();
    let mut out = String::new();
    for f in files {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        out.push_str(&format!("== {f}\n"));
        let module = MemoryModule { name: "m".into(), files: vec![(f.clone(), text)], dependencies: Vec::new(), friends: Vec::new(), language: LanguageVersionSettings::default() };
        let p: &'static ktrs_resolve::harness::MemoryProject = Box::leak(Box::new(build(&[module], &cp)));
        let r = &p.resolver;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            ktrs_resolve::phases::run_header_phases_sequential(r);
            run_status(r, &scope_sessions(r));
            let input = FileInput { r, session: ktrs_sema::symbols::SessionId(0), file_idx: 0, tree: &p.trees[0], bodies: &NoBodies, settings: &settings };
            check_file(&input, Checkers::jvm())
        }));
        let Ok(diags) = result else {
            out.push_str("panic\n");
            continue;
        };
        let mut lines: Vec<String> = diags
            .iter()
            .map(|d| {
                let range = match d.range(&p.trees[d.file.idx()]) {
                    Some((s, e)) => format!("{s} {e}"),
                    None => "- -".into(),
                };
                let args: Vec<String> = d.args.iter().map(|a| a.replace('\\', "\\\\").replace('\n', "\\n")).collect();
                format!("{} {range} {:?} [{}]\n", d.factory, d.severity, args.join("|"))
            })
            .collect();
        lines.sort();
        out.extend(lines);
    }
    Ok(out)
}
