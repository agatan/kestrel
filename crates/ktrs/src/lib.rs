//! ktrs command line interface as a library, so that custom rule sets can be linked into
//! a project-specific binary.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use rayon::prelude::*;

mod typed;


fn usage() -> ExitCode {
    eprintln!(
        "usage:
  ktrs parse <paths...>                       parse all .kt/.kts files, report syntax errors and timing
  ktrs check --model model.json [--diagnostics N]  analyze a Gradle project exported by gradle/ktrs-model.init.gradle
  ktrs lint --model model.json [--task detekt] [--format text|checkstyle] [--auto-correct|--no-auto-correct] [--no-write]
            [--rules ktrs-rules.yml]
                                              lint the inputs of the project's detekt tasks (tasks with a
                                              classpath, e.g. detektMain, run type-resolution rules)
  ktrs lint [--config detekt.yml] [--rules ktrs-rules.yml] [--build-upon-default-config[=true|false]] [--base dir]
            [--format text|checkstyle] <paths...>
      --build-upon-default-config  layer --config over detekt's default config (default: true,
                                   like the Gradle plugin convention); without a --config file
                                   the default config is always used
      --rules                      custom pattern rules (docs/CUSTOM_RULES.md); ktrs-rules.yml next to
                                   the detekt config is loaded automatically"
    );
    ExitCode::from(2)
}

/// Collect `.kt`/`.kts` files under `paths` (respecting .gitignore, skipping build dirs),
/// walking directories in parallel.
fn collect_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    use std::sync::Mutex;
    let out = Mutex::new(Vec::new());
    for p in paths {
        if p.is_file() {
            out.lock().unwrap().push(p.clone());
            continue;
        }
        let walker = ignore::WalkBuilder::new(p)
            .hidden(true)
            .filter_entry(|e| e.file_name() != "build" && e.file_name() != ".gradle")
            .build_parallel();
        walker.run(|| {
            let out = &out;
            let mut local = Vec::new();
            struct Flush<'a>(&'a Mutex<Vec<PathBuf>>, Vec<PathBuf>);
            impl Drop for Flush<'_> {
                fn drop(&mut self) {
                    self.0.lock().unwrap().append(&mut self.1);
                }
            }
            let mut flush = Flush(out, std::mem::take(&mut local));
            Box::new(move |entry| {
                match entry {
                    Ok(e) => {
                        let path = e.path();
                        if e.file_type().is_some_and(|t| t.is_file()) && matches!(path.extension().and_then(|x| x.to_str()), Some("kt") | Some("kts")) {
                            flush.1.push(path.to_path_buf());
                        }
                    }
                    Err(err) => eprintln!("warning: {err}"),
                }
                ignore::WalkState::Continue
            })
        });
    }
    let mut v = out.into_inner().unwrap();
    v.sort();
    v
}

fn read_all(files: &[PathBuf]) -> Result<Vec<(String, String)>, String> {
    files
        .par_iter()
        .map(|p| std::fs::read_to_string(p).map(|t| (p.to_string_lossy().into_owned(), t)).map_err(|e| format!("{}: {e}", p.display())))
        .collect()
}

fn cmd_parse(args: &[String]) -> ExitCode {
    let paths: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
    let t0 = Instant::now();
    let files = collect_files(&paths);
    let t_walk = t0.elapsed();
    let sources = match read_all(&files) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let t_read = t0.elapsed();
    let bytes: usize = sources.iter().map(|(_, t)| t.len()).sum();
    let lines: usize = sources.iter().map(|(_, t)| t.bytes().filter(|&b| b == b'\n').count()).sum();
    let t1 = Instant::now();
    let results: Vec<(usize, Vec<(u32, String)>)> = sources
        .par_iter()
        .map(|(path, text)| {
            let tree = if path.ends_with(".kts") { ktrs_syntax::parse_script(text) } else { ktrs_syntax::parse_file(text) };
            let errs = tree.errors().map(|(n, m)| (tree.node(n).start, m.to_owned())).collect();
            (tree.len(), errs)
        })
        .collect();
    let t_parse = t1.elapsed();
    let nodes: usize = results.iter().map(|r| r.0).sum();
    let mut n_err = 0;
    for ((path, text), (_, errs)) in sources.iter().zip(&results) {
        for (off, msg) in errs {
            n_err += 1;
            if n_err <= 50 {
                let line = text[..*off as usize].bytes().filter(|&b| b == b'\n').count() + 1;
                eprintln!("{path}:{line}: {msg}");
            }
        }
    }
    eprintln!(
        "{} files, {} lines, {:.1} MB, {} nodes; walk {:?}, read {:?}, parse {:?} ({:.0} MB/s); {} syntax errors",
        files.len(),
        lines,
        bytes as f64 / 1e6,
        nodes,
        t_walk,
        t_read - t_walk,
        t_parse,
        bytes as f64 / 1e6 / t_parse.as_secs_f64(),
        n_err
    );
    if n_err > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// Apply the autocorrect edits of `issues` to the files and write them back.
fn write_fixes(sources: &[(String, String)], issues: &[ktrs_lint::Issue]) -> Result<usize, String> {
    let mut by_path: std::collections::HashMap<&str, Vec<&ktrs_lint::Issue>> = std::collections::HashMap::new();
    for i in issues.iter().filter(|i| !i.finding.edits.is_empty()) {
        by_path.entry(i.path.as_str()).or_default().push(i);
    }
    let mut written = 0;
    for (path, text) in sources {
        let Some(file_issues) = by_path.get(path.as_str()) else { continue };
        let normalized = ktrs_lint::engine::normalize_line_separators(text);
        if let Some(fixed) = ktrs_lint::engine::apply_edits(&normalized, file_issues) {
            let out = ktrs_lint::engine::restore_line_separators(text, fixed);
            std::fs::write(path, out).map_err(|e| format!("{path}: {e}"))?;
            written += 1;
        }
    }
    Ok(written)
}

/// detekt's build failure: issues with severity error that were not auto-corrected.
fn exit_code(issues: &[ktrs_lint::Issue]) -> ExitCode {
    if issues.iter().any(|i| i.severity == ktrs_lint::Severity::Error && !i.auto_corrected) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// `ktrs lint --model model.json [--task detekt]`: lint exactly the inputs of the project's
/// detekt Gradle tasks (sources, config, buildUponDefaultConfig, basePath).
/// Custom rules (`ktrs-rules.yml`): the `--rules` files plus the `ktrs-rules.yml` next to each
/// detekt config file.
fn custom_rules(explicit: &[PathBuf], configs: &[PathBuf]) -> Result<Vec<ktrs_lint::custom::CustomRule>, String> {
    let mut files: Vec<PathBuf> = explicit.to_vec();
    for c in configs {
        if let Some(dir) = c.parent() {
            let f = dir.join(ktrs_lint::custom::RULES_FILE_NAME);
            if f.is_file() && !files.contains(&f) {
                files.push(f);
            }
        }
    }
    let mut rules: Vec<ktrs_lint::custom::CustomRule> = Vec::new();
    for f in &files {
        for r in ktrs_lint::custom::load(f)? {
            if rules.iter().any(|x| x.meta.rule_set == r.meta.rule_set && x.meta.id == r.meta.id) {
                return Err(format!("{}: rule `{}` is already defined by another rules file", f.display(), r.meta.id));
            }
            rules.push(r);
        }
    }
    Ok(rules)
}

#[allow(clippy::too_many_arguments)]
fn cmd_lint_model(model_path: &str, task: &str, format: &str, auto_correct_override: Option<bool>, write: bool, rules_files: &[PathBuf], extra: &[ExtraRules]) -> ExitCode {
    let model = match ktrs_project::GradleModel::load(Path::new(model_path)) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let tasks: Vec<_> = model.detekt.iter().filter(|t| t.task == task).collect();
    let mut fixed_files = 0;
    if tasks.is_empty() {
        eprintln!("error: no `{task}` tasks in {model_path} (re-export the model with gradle/ktrs-model.init.gradle)");
        return ExitCode::from(2);
    }
    for t in &tasks {
        if let Some(b) = &t.baseline {
            if b.exists() {
                eprintln!("error: {}: detekt baselines are not supported yet ({})", t.project, b.display());
                return ExitCode::from(2);
            }
        }
        if t.all_rules == Some(true) {
            eprintln!("error: {}: `allRules = true` is not supported yet", t.project);
            return ExitCode::from(2);
        }
    }
    // detekt's Gradle plugin passes `--analysis-mode full` to tasks with a non-empty classpath
    // (`detektMain`, `detektTest`, ...) and `light` otherwise (`detekt`).
    let full_mode = |t: &ktrs_project::DetektTask| match &t.classpath {
        ktrs_project::Resolved::Ok(cp) => !cp.is_empty(),
        ktrs_project::Resolved::Failed { error } => {
            eprintln!("warning: {}:{}: the classpath could not be resolved by Gradle, rules requiring type resolution are skipped: {error}", t.project, t.task);
            false
        }
    };
    // Group tasks with identical settings so that each distinct configuration builds one engine.
    let providers = all_providers(extra);
    let mut groups: Vec<((Vec<PathBuf>, bool, PathBuf, bool, bool), Vec<PathBuf>)> = Vec::new();
    for t in &tasks {
        let key = (
            t.config.clone(),
            t.build_upon_default_config.unwrap_or(false),
            t.base_path.clone().unwrap_or_else(|| model.root_dir.clone()),
            auto_correct_override.unwrap_or(t.auto_correct.unwrap_or(false)),
            full_mode(t),
        );
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, files)) => files.extend(t.sources.iter().cloned()),
            None => groups.push((key, t.sources.clone())),
        }
    }
    let t0 = Instant::now();
    // Resolve the compilations of all files linted in full mode once.
    let typed_files: rustc_hash::FxHashSet<PathBuf> = groups.iter().filter(|(k, _)| k.4).flat_map(|(_, f)| f.iter().cloned()).collect();
    let typed = if typed_files.is_empty() {
        None
    } else {
        match typed::TypedAnalysis::resolve(Path::new(model_path), &typed_files) {
            Ok(a) => {
                let phases: Vec<String> = a.timings.iter().map(|(n, d)| format!("{n} {d:?}")).collect();
                eprintln!("type resolution: {} sessions, {} files; {}", a.analysis.sessions.len(), a.analysis.files.len(), phases.join(", "));
                Some(a)
            }
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        }
    };
    let t_lint = Instant::now();
    let mut all_issues = Vec::new();
    let mut n_files = 0;
    let mut skipped: std::collections::BTreeMap<&'static str, usize> = std::collections::BTreeMap::new();
    let mut n_typed = 0usize;
    for ((configs, build_upon, base, auto_correct, full), mut files) in groups {
        files.sort();
        files.dedup();
        files.retain(|f| matches!(f.extension().and_then(|e| e.to_str()), Some("kt") | Some("kts")));
        let mut user: Option<ktrs_lint::Config> = None;
        for c in configs.iter().rev() {
            let cfg = match std::fs::read_to_string(c).map_err(|e| e.to_string()).and_then(|t| ktrs_lint::Config::from_yaml_str(&t).map_err(|e| e.to_string())) {
                Ok(x) => x,
                Err(e) => {
                    eprintln!("error: {}: {e}", c.display());
                    return ExitCode::from(2);
                }
            };
            // detekt: later config files override earlier ones.
            user = Some(match user {
                Some(prev) => cfg.with_fallback(&prev),
                None => cfg,
            });
        }
        let config = ktrs_lint::default_config::effective_config(user, build_upon, &providers);
        let engine = if full { ktrs_lint::Engine::with_type_resolution(&providers, &config, &base) } else { ktrs_lint::Engine::new(&providers, &config, &base) };
        let mut engine = match engine {
            Ok(e) => e,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        };
        let custom = match custom_rules(rules_files, &configs) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        };
        if let Err(e) = engine.add_custom_rules(&custom, &config) {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
        engine.autocorrect = auto_correct;
        let sources = match read_all(&files) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("error: {e}");
                return ExitCode::from(2);
            }
        };
        n_files += files.len();
        let issues = match (&typed, full && engine.type_aware_rule_count() > 0) {
            (Some(typed), true) => {
                let results: Vec<(Vec<ktrs_lint::Issue>, Option<&'static str>)> = ktrs_resolve::body::pipeline::with_big_stacks(|| {
                    sources
                        .par_iter()
                        .map(|(path, text)| {
                            let file = typed.file(Path::new(path)).map_err(|u| match u {
                                typed::Unavailable::NotInCompilation => "not a source of an exported compilation",
                                typed::Unavailable::IncompleteSession => "compilation depends on compilations that were not exported",
                                typed::Unavailable::InternalError => "internal resolution error",
                            });
                            // The resolved tree is of the file as read; detekt lints LF-normalized text.
                            let file = file.and_then(|f| if text.contains('\r') { Err("CR line separators") } else { Ok(f) });
                            match file {
                                Ok(f) => {
                                    let semantic = typed.semantic(f);
                                    (engine.lint_with_semantic(path, typed.tree(f), Some(&semantic)), None)
                                }
                                Err(reason) => {
                                    let text = ktrs_lint::engine::normalize_line_separators(text);
                                    let tree = if path.ends_with(".kts") { ktrs_syntax::parse_script(&text) } else { ktrs_syntax::parse_file(&text) };
                                    (engine.lint(path, &tree), Some(reason))
                                }
                            }
                        })
                        .collect()
                });
                let mut issues = Vec::new();
                for (i, reason) in results {
                    match reason {
                        Some(r) => *skipped.entry(r).or_default() += 1,
                        None => n_typed += 1,
                    }
                    issues.extend(i);
                }
                issues.sort_by(|a, b| (&a.path, a.finding.start, a.finding.rule).cmp(&(&b.path, b.finding.start, b.finding.rule)));
                issues
            }
            _ => engine.lint_files(&sources),
        };
        if auto_correct && write {
            match write_fixes(&sources, &issues) {
                Ok(n) => fixed_files += n,
                Err(e) => {
                    eprintln!("error: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        all_issues.extend(issues);
    }
    for (reason, n) in &skipped {
        eprintln!("warning: {n} files linted without type resolution ({reason}); rules requiring types are skipped for them");
    }
    if typed.is_some() {
        eprintln!("{n_typed} files linted with type resolution in {:?}", t_lint.elapsed());
    }
    let out = match format {
        "checkstyle" => ktrs_lint::report::checkstyle(&all_issues),
        _ => ktrs_lint::report::text(&all_issues),
    };
    print!("{out}");
    let corrected = all_issues.iter().filter(|i| i.auto_corrected).count();
    eprintln!(
        "{} `{task}` tasks, {} files, {} issues ({} auto-corrected, {} files rewritten) in {:?}",
        tasks.len(),
        n_files,
        all_issues.len(),
        corrected,
        fixed_files,
        t0.elapsed()
    );
    exit_code(&all_issues)
}

fn cmd_lint(args: &[String], extra: &[ExtraRules]) -> ExitCode {
    if let Some(i) = args.iter().position(|a| a == "--model") {
        let Some(model) = args.get(i + 1) else { return usage() };
        let task = args.iter().position(|a| a == "--task").and_then(|j| args.get(j + 1)).map(String::as_str).unwrap_or("detekt");
        let format = args.iter().position(|a| a == "--format").and_then(|j| args.get(j + 1)).map(String::as_str).unwrap_or("text");
        let auto_correct = if args.iter().any(|a| a == "--auto-correct") {
            Some(true)
        } else if args.iter().any(|a| a == "--no-auto-correct") {
            Some(false)
        } else {
            None
        };
        let write = !args.iter().any(|a| a == "--no-write");
        let rules: Vec<PathBuf> = args.iter().enumerate().filter(|(_, a)| *a == "--rules").filter_map(|(j, _)| args.get(j + 1)).map(PathBuf::from).collect();
        return cmd_lint_model(model, task, format, auto_correct, write, &rules, extra);
    }
    let mut config_path = None;
    let mut base = None;
    let mut format = "text".to_owned();
    let mut build_upon_default_config = true;
    let mut auto_correct = false;
    let mut rules_files: Vec<PathBuf> = Vec::new();
    let mut paths = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--config" => config_path = it.next().cloned(),
            "--rules" => match it.next() {
                Some(r) => rules_files.push(PathBuf::from(r)),
                None => return usage(),
            },
            "--build-upon-default-config" | "--build-upon-default-config=true" => build_upon_default_config = true,
            "--build-upon-default-config=false" => build_upon_default_config = false,
            "--base" => base = it.next().cloned(),
            "--auto-correct" => auto_correct = true,
            "--format" => format = it.next().cloned().unwrap_or_default(),
            _ => paths.push(PathBuf::from(a)),
        }
    }
    // `ktrs-rules.yml` is looked up next to the detekt config, or in the base directory.
    let rules_anchor: Option<PathBuf> = config_path.as_ref().map(PathBuf::from);
    let user_config = match config_path {
        Some(p) => match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| ktrs_lint::Config::from_yaml_str(&t).map_err(|e| e.to_string())) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("error: {p}: {e}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };
    let providers = all_providers(extra);
    let config = ktrs_lint::default_config::effective_config(user_config, build_upon_default_config, &providers);
    let base = base.map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().expect("cwd"));
    let base = std::fs::canonicalize(&base).unwrap_or(base);
    let mut engine = match ktrs_lint::Engine::new(&providers, &config, Path::new(&base)) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let anchor = rules_anchor.unwrap_or_else(|| base.join("detekt.yml"));
    let custom = match custom_rules(&rules_files, std::slice::from_ref(&anchor)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let skipped_typed = custom.iter().filter(|r| r.meta.requires_types).count();
    if skipped_typed > 0 {
        eprintln!("warning: {skipped_typed} custom rules need type resolution and are skipped (use `ktrs lint --model ... --task detektMain`)");
    }
    if let Err(e) = engine.add_custom_rules(&custom, &config) {
        eprintln!("error: {e}");
        return ExitCode::from(2);
    }
    let files = collect_files(&paths);
    let sources = match read_all(&files) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    engine.autocorrect = auto_correct;
    let t = Instant::now();
    let issues = engine.lint_files(&sources);
    if auto_correct {
        if let Err(e) = write_fixes(&sources, &issues) {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    }
    let out = match format.as_str() {
        "checkstyle" => ktrs_lint::report::checkstyle(&issues),
        _ => ktrs_lint::report::text(&issues),
    };
    print!("{out}");
    eprintln!("{} files, {} rules, {} issues in {:?}", files.len(), engine.rule_count(), issues.len(), t.elapsed());
    exit_code(&issues)
}

/// The JDK runtime image (`$JAVA_HOME/lib/modules`), the platform classpath of kotlinc.
fn jdk_image() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(std::path::PathBuf::from).or_else(|| {
        let out = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
        out.status.success().then(|| std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
    })?;
    let modules = home.join("lib/modules");
    modules.exists().then_some(modules)
}

fn cmd_check(args: &[String]) -> ExitCode {
    let mut model = None;
    let mut show_diagnostics = usize::MAX;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => model = it.next().cloned(),
            "--diagnostics" => match it.next().and_then(|n| n.parse().ok()) {
                Some(n) => show_diagnostics = n,
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    let Some(model) = model else { return usage() };
    let t0 = Instant::now();
    let project = match ktrs_project::GradleModel::load(Path::new(&model)).and_then(ktrs_project::Project::from_model) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    for f in &project.failed {
        eprintln!("warning: {}:{} was not exported by Gradle (no classpath) and is skipped: {}", f.project, f.task, f.error);
    }
    let mut analysis = match ktrs_resolve::driver::Analysis::load(project) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    match jdk_image() {
        Some(jdk) => {
            for s in &mut analysis.sessions {
                s.session.binary_classpath.push(jdk.clone());
            }
        }
        None => eprintln!("warning: no JDK found (JAVA_HOME): JDK classes are not on the classpath"),
    }
    let classes: usize = analysis.sessions.iter().map(|s| s.sources.class_count()).sum();
    eprintln!(
        "{} sessions, {} files, {} source classes; parse+hir {:?}, index {:?}",
        analysis.sessions.len(),
        analysis.files.len(),
        classes,
        analysis.timings.parse_and_build,
        analysis.timings.index,
    );
    let t1 = Instant::now();
    let resolver: &'static ktrs_resolve::session::Resolver = match ktrs_resolve::session::resolver_with_binary_classpaths(&analysis) {
        Ok(r) => Box::leak(Box::new(r)),
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    let t2 = Instant::now();
    let (h, b, phase) = ktrs_resolve::body::pipeline::with_big_stacks(|| {
        let h = ktrs_resolve::phases::run_header_phases(resolver);
        let phase = ktrs_resolve::body::pipeline::create_phase(resolver);
        let b = ktrs_resolve::body::pipeline::run(phase, true);
        (h, b, phase)
    });
    let t3 = Instant::now();
    let mut diagnostics = resolver.sink.take_sorted();
    let files: Vec<_> = analysis.files.iter().map(|f| f.id).collect();
    diagnostics.extend(ktrs_resolve::body::pipeline::collect_diagnostics(phase, &files));
    let diagnostic_settings: Vec<ktrs_resolve::checkers::factory::DiagnosticSettings> =
        analysis.sessions.iter().map(|s| ktrs_resolve::checkers::factory::DiagnosticSettings::from_project(&s.session.settings)).collect();
    let diagnostics = ktrs_resolve::body::pipeline::run_checkers(
        phase,
        &|f| &analysis.files[f.idx()].tree,
        &files,
        &|s| &diagnostic_settings[s.0 as usize],
        diagnostics,
    );
    let t4 = Instant::now();
    eprintln!(
        "phases: sessions {:?}, imports {:?}, supertypes {:?}, sealed {:?}, types {:?}, import checks {:?}, status {:?}, implicit types {:?}, body {:?}, diagnostics {:?}; total {:?}",
        t2 - t1,
        h.imports,
        h.supertypes,
        h.sealed,
        h.types,
        h.import_checks,
        b.status,
        b.implicit_types,
        b.body_resolve,
        t4 - t3,
        t0.elapsed()
    );
    // Sessions whose classpath lacks the output of a compilation that was not exported (its
    // sources are not analyzed and its classes were never built) cannot resolve cleanly.
    let n = analysis.sessions.len();
    let mut incomplete: Vec<bool> = analysis
        .sessions
        .iter()
        .map(|s| {
            s.session.binary_classpath.iter().any(|p| {
                let text = p.to_string_lossy();
                !p.exists() && (text.contains("/build/classes/kotlin/") || text.contains("/build/libs/"))
            })
        })
        .collect();
    loop {
        let mut changed = false;
        for i in 0..n {
            if !incomplete[i] && analysis.sessions[i].session.source_dependencies.iter().any(|d| incomplete[d.0 as usize]) {
                incomplete[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let skipped_sessions = incomplete.iter().filter(|x| **x).count();
    if skipped_sessions > 0 {
        eprintln!("warning: {skipped_sessions} sessions depend on compilations that were not exported; their diagnostics are not reported");
    }
    let mut reported = Vec::new();
    let mut skipped_diagnostics = 0usize;
    for d in &diagnostics {
        let f = &analysis.files[d.file.idx()];
        if incomplete[f.session.0 as usize] {
            skipped_diagnostics += 1;
            continue;
        }
        // Severities and `@Suppress` were applied by the checker stage; `-nowarn` and
        // `-Werror` are applied here like the CLI's message collector.
        let settings = &diagnostic_settings[f.session.0 as usize];
        if !settings.is_reported(d.severity) {
            continue;
        }
        // Positioning strategies that differ in the project's compiler release.
        let range = match settings.positioning_override(d.factory) {
            Some(positioning) => ktrs_resolve::diagnostics::Diagnostic { positioning, ..d.clone() }.range(&f.tree),
            None => d.range(&f.tree),
        };
        if let Some(range) = range {
            reported.push((d, d.severity, settings.fails_compilation(d.severity), range));
        }
    }
    // `GroupingMessageCollector.flush`: a compilation with errors reports only its errors unless
    // `-Xreport-all-warnings` is given.
    let mut session_has_errors = vec![false; n];
    for (d, severity, _, _) in &reported {
        if *severity == ktrs_resolve::diagnostics::Severity::Error {
            session_has_errors[analysis.files[d.file.idx()].session.0 as usize] = true;
        }
    }
    reported.retain(|(d, severity, _, _)| {
        let s = analysis.files[d.file.idx()].session.0 as usize;
        *severity == ktrs_resolve::diagnostics::Severity::Error || !session_has_errors[s] || diagnostic_settings[s].report_all_warnings
    });
    reported.sort_by(|a, b| (analysis.files[a.0.file.idx()].path.as_path(), a.3).cmp(&(analysis.files[b.0.file.idx()].path.as_path(), b.3)));
    let mut errors = 0usize;
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (i, (d, severity, fails, (start, _))) in reported.iter().enumerate() {
        *counts.entry(d.factory).or_default() += 1;
        if *fails {
            errors += 1;
        }
        if i >= show_diagnostics {
            continue;
        }
        let f = &analysis.files[d.file.idx()];
        let text = f.tree.text();
        let before = &text[..*start as usize];
        let line = before.matches('\n').count() + 1;
        let col = before.len() - before.rfind('\n').map(|p| p + 1).unwrap_or(0) + 1;
        let prefix = if *severity == ktrs_resolve::diagnostics::Severity::Error { "e" } else { "w" };
        let args = if d.args.is_empty() { String::new() } else { format!(": {}", d.args.join(", ")) };
        println!("{prefix}: file://{}:{line}:{col} {}{args}", f.path.display(), d.factory);
    }
    let mut failures = b.failures.clone();
    failures.sort();
    failures.dedup_by(|a, b| a.0 == b.0);
    for (f, msg) in &failures {
        println!("e: file://{}: internal error: {}", analysis.files[f.idx()].path.display(), msg.lines().next().unwrap_or(""));
        errors += 1;
    }
    eprintln!("{} diagnostics ({} errors); {} diagnostics in incomplete sessions not reported; {} files failed", reported.len(), errors, skipped_diagnostics, failures.len());
    for (f, n) in &counts {
        eprintln!("  {f}: {n}");
    }
    if errors > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

/// A function returning additional rule providers (custom rule sets).
pub type ExtraRules = fn() -> Vec<ktrs_lint::RuleProvider>;

fn all_providers(extra: &[ExtraRules]) -> Vec<ktrs_lint::RuleProvider> {
    let mut v = ktrs_lint::rules::all();
    for f in extra {
        v.extend(f());
    }
    v
}

/// Entry point of the `ktrs` CLI. Custom rule sets are added by building your own binary:
///
/// ```ignore
/// fn main() -> std::process::ExitCode {
///     ktrs::run(std::env::args().skip(1).collect(), &[my_rules::providers])
/// }
/// ```
pub fn run(args: Vec<String>, extra: &[ExtraRules]) -> ExitCode {
    // The parser and resolver are recursive ports of the Kotlin compiler; deeply nested
    // real-world code needs far more than the default 2 MiB thread stack.
    rayon::ThreadPoolBuilder::new().stack_size(64 << 20).build_global().expect("thread pool");
    match args.first().map(|s| s.as_str()) {
        Some("parse") => cmd_parse(&args[1..]),
        Some("lint") => cmd_lint(&args[1..], extra),
        Some("check") => cmd_check(&args[1..]),
        _ => usage(),
    }
}
