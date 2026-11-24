//! ktrs command line interface as a library, so that custom rule sets can be linked into
//! a project-specific binary.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use rayon::prelude::*;

mod abi;
mod cache;
mod baseline;
mod check;
mod check_output;
mod headers;
#[cfg(feature = "heap-profile")]
pub mod heap_profile;
mod plugin_rules;
mod typed;


fn usage() -> ExitCode {
    eprintln!(
        "usage:
  ktrs --version

  ktrs check [project-dir] [--fix] [--types-only] [--format text|json|checkstyle]
      Type-check (kotlinc's diagnostics) and lint (detekt + ktlint, with type resolution) a
      Gradle project from its model (build/ktrs/model.json). `./gradlew ktrsCheck` (Gradle
      plugin `dev.ktrs` on the root project) runs the source generators (KSP, ...), exports
      the model and runs this; run ktrs check directly to re-check after edits. Custom rules:
      ktrs-rules.yml next to detekt.yml.
      --fix            write detekt/ktlint auto-corrections to the files
      --types-only     kotlinc's diagnostics only: skip the lint (alias --no-lint); the exit code
                       is kotlinc's verdict
      --format json    one JSON document on stdout (diagnostics and lint issues with file, line,
                       column, severity, factory/rule, message); progress stays on stderr
      --checkstyle     lint report in checkstyle XML (same as --format checkstyle)

  ktrs headers --compilation <model.json|compilation.json|compiler.args> [--task :module:compileKotlin] --out <dir>
      Experimental: emit JVM declaration headers from explicit compilation inputs.

  ktrs lint [--config detekt.yml] [--rules ktrs-rules.yml] [--build-upon-default-config[=true|false]]
            [--base dir] [--format text|checkstyle] [--auto-correct] [--detekt-version 1.23.8] <paths...>
      Lint files without a Gradle project (detekt's default config unless --config).
      --detekt-version 1.x reads the config as detekt 1.x with detekt-formatting does."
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

pub(crate) fn read_all(files: &[PathBuf]) -> Result<Vec<(String, String)>, String> {
    files
        .par_iter()
        .map(|p| std::fs::read_to_string(p).map(|t| (p.to_string_lossy().into_owned(), t)).map_err(|e| format!("{}: {e}", p.display())))
        .collect()
}

/// Apply the autocorrect edits of `issues` to the files and write them back.
pub(crate) fn write_fixes<T: AsRef<str>>(sources: &[(String, T)], issues: &[ktrs_lint::Issue]) -> Result<usize, String> {
    let mut by_path: std::collections::HashMap<&str, Vec<&ktrs_lint::Issue>> = std::collections::HashMap::new();
    for i in issues.iter().filter(|i| !i.finding.edits.is_empty()) {
        by_path.entry(i.path.as_str()).or_default().push(i);
    }
    let mut written = 0;
    for (path, text) in sources {
        let Some(file_issues) = by_path.get(path.as_str()) else { continue };
        let text = text.as_ref();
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
pub(crate) fn exit_code(issues: &[ktrs_lint::Issue]) -> ExitCode {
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
pub(crate) fn custom_rules(explicit: &[PathBuf], configs: &[PathBuf]) -> Result<Vec<ktrs_lint::custom::CustomRule>, String> {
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

fn cmd_lint(args: &[String], extra: &[ExtraRules]) -> ExitCode {
    let mut config_path = None;
    let mut base = None;
    let mut format = "text".to_owned();
    let mut build_upon_default_config = true;
    let mut auto_correct = false;
    let mut rules_files: Vec<PathBuf> = Vec::new();
    let mut detekt_version: Option<String> = None;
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
            "--detekt-version" => match it.next() {
                Some(v) => detekt_version = Some(v.clone()),
                None => return usage(),
            },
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
    // detekt 1.x (`--detekt-version 1.x`): its config dialect, with the detekt-formatting plugin.
    let detekt1 = detekt_version.as_deref().is_some_and(ktrs_lint::detekt1::is_detekt1);
    let providers = if detekt1 {
        let mut p = ktrs_lint::detekt1::rules(&ktrs_lint::rules::all(), true).providers;
        p.extend(extra.iter().flat_map(|f| f()));
        p
    } else {
        all_providers(extra)
    };
    let config = if detekt1 {
        ktrs_lint::detekt1::effective_config(user_config, build_upon_default_config, &providers, true)
    } else {
        ktrs_lint::default_config::effective_config(user_config, build_upon_default_config, &providers)
    };
    if detekt1 {
        let unported = ktrs_lint::detekt1::unported_active_rules(&config, &ktrs_lint::detekt1::rules(&ktrs_lint::rules::all(), true).unported);
        if !unported.is_empty() {
            eprintln!("warning: detekt 1.x: {} active rules have no ktrs implementation (detekt 2 removed them) and are not checked: {}", unported.len(), unported.join(", "));
        }
    }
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
    if detekt1 {
        let policy = ktrs_lint::detekt1::FailurePolicy::of(&config);
        return if policy.fails(policy.weighted_count(&issues)) { ExitCode::from(1) } else { ExitCode::SUCCESS };
    }
    exit_code(&issues)
}

/// The JDK runtime image (`$JAVA_HOME/lib/modules`), the platform classpath of kotlinc.
pub(crate) fn jdk_image() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("JAVA_HOME").map(std::path::PathBuf::from).or_else(|| {
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("/usr/libexec/java_home").output().ok()?;
            out.status.success().then(|| std::path::PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
        }
        #[cfg(not(target_os = "macos"))]
        {
            // java on Linux is commonly an alternatives symlink; ask the runtime for its home.
            let out = std::process::Command::new("java").args(["-XshowSettings:properties", "-version"]).output().ok()?;
            if !out.status.success() {
                return None;
            }
            String::from_utf8_lossy(&out.stderr).lines().find_map(|line| {
                line.trim().strip_prefix("java.home = ").map(std::path::PathBuf::from)
            })
        }
    })?;
    let modules = home.join("lib/modules");
    modules.exists().then_some(modules)
}

/// `ktrs check`: type check and lint of the project model exported by the `dev.ktrs` Gradle plugin.
fn cmd_check(args: &[String], extra: &[ExtraRules]) -> ExitCode {
    let mut dir: Option<PathBuf> = None;
    let mut options = check::Options { format: check_output::Format::Text, fix: false, types_only: false };
    // A bad argument does not end the parsing: `--format json` may follow it.
    let mut bad_argument = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--fix" => options.fix = true,
            "--types-only" | "--no-lint" => options.types_only = true,
            "--checkstyle" => options.format = check_output::Format::Checkstyle,
            "--format" => match it.next().and_then(|f| check_output::Format::parse(f)) {
                Some(f) => options.format = f,
                None => bad_argument = true,
            },
            a if a.starts_with("--format=") => match check_output::Format::parse(&a["--format=".len()..]) {
                Some(f) => options.format = f,
                None => bad_argument = true,
            },
            a if a.starts_with('-') => bad_argument = true,
            a if dir.is_none() => dir = Some(PathBuf::from(a)),
            _ => bad_argument = true,
        }
    }
    // Every exit 2 of `--format json` still writes the document (nothing in the other formats).
    let not_checked = |code: ExitCode| {
        check_output::Output::new(options.format).finish(2);
        code
    };
    if bad_argument {
        return not_checked(usage());
    }
    if options.types_only && options.fix {
        eprintln!("error: --fix needs the lint: it cannot be combined with --types-only");
        return not_checked(ExitCode::from(2));
    }
    if options.types_only && options.format == check_output::Format::Checkstyle {
        eprintln!("error: the checkstyle format reports lint issues only: it cannot be combined with --types-only");
        return not_checked(ExitCode::from(2));
    }
    let dir = dir.unwrap_or_else(|| PathBuf::from("."));
    let model = dir.join("build/ktrs/model.json");
    if !model.exists() {
        eprintln!(
            "error: {} does not exist: export it with `./gradlew ktrsCheck` (Gradle plugin `dev.ktrs`) \
             (runs the source generators, writes the model and runs ktrs check)",
            model.display()
        );
        return not_checked(ExitCode::from(2));
    }
    check::run(&dir, &options, extra)
}

/// A function returning additional rule providers (custom rule sets).
pub type ExtraRules = fn() -> Vec<ktrs_lint::RuleProvider>;

pub(crate) fn all_providers(extra: &[ExtraRules]) -> Vec<ktrs_lint::RuleProvider> {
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
        Some("--version" | "-V" | "version") if args.len() == 1 => {
            println!("ktrs {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("lint") => cmd_lint(&args[1..], extra),
        Some("check") => cmd_check(&args[1..], extra),
        Some("headers") => headers::run(&args[1..]),
        _ => usage(),
    }
}
