//! Explicit, single-compilation header generation. No Gradle invocation or stale-output reuse.
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use ktrs_project::{Compilation, CompilationEntry, GradleModel, Project};
use ktrs_resolve::{body::pipeline, diagnostics::Severity, driver::Analysis};
use ktrs_sema::symbols::SessionId;

pub fn run(args: &[String]) -> ExitCode {
    match execute(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

fn execute(args: &[String]) -> Result<(), String> {
    let mut compilation = None;
    let mut task = None;
    let mut out = None;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let slot = match arg.as_str() {
            "--compilation" => &mut compilation,
            "--task" => &mut task,
            "--out" => &mut out,
            _ => return Err(format!("unknown headers argument: {arg}")),
        };
        if slot.is_some() {
            return Err(format!("duplicate {arg}"));
        }
        *slot = Some(
            it.next()
                .ok_or_else(|| format!("missing value for {arg}"))?
                .clone(),
        );
    }
    let input = compilation.ok_or("headers requires --compilation <file>")?;
    let output = PathBuf::from(out.ok_or("headers requires --out <directory>")?);
    eprintln!(
        "experimental: JVM header generation is not yet a replacement for kotlinc -Xheader-mode"
    );
    let started = Instant::now();
    let mut compilation = load_compilation(Path::new(&input), task.as_deref())?;
    // Unlike check, deliberately retain upstream compilation outputs as binary inputs.
    // A Gradle task supplies freshly emitted upstream headers on this explicit classpath.
    // The compilation is the only one of its project: no classpath entry stands for it.
    compilation.outputs = vec![compilation.destination.clone()];
    for path in compilation
        .sources
        .iter()
        .chain(&compilation.libraries)
        .chain(&compilation.friend_paths)
    {
        if !path.exists() {
            return Err(format!(
                "compilation input does not exist: {}",
                path.display()
            ));
        }
    }
    let settings = ktrs_project::LanguageSettings::from_compilation(&compilation);
    ktrs_resolve::session::LanguageVersionSettings::from_project(&settings)?;
    for arg in &settings.unknown_args {
        if !matches!(
            arg.as_str(),
            "-Xheader-mode"
                | "-Xjvm-default=enable"
                | "-Xno-param-assertions"
                | "-Xno-call-assertions"
                | "-Xno-receiver-assertions"
                | "-Xno-source-debug-extension"
        ) && !arg.starts_with("-Xbackend-threads=")
        {
            return Err(format!(
                "experimental headers do not support compiler option {arg}"
            ));
        }
    }
    let root_dir = compilation.project_dir.clone();
    let project = Project::from_model(GradleModel {
        root_dir,
        gradle_version: String::new(),
        compilations: vec![CompilationEntry::Ok(compilation)],
        detekt: vec![],
    })
    .map_err(|e| e.to_string())?;
    // all-open (incl. the spring preset) and no-arg (incl. jpa) are emulated; kotlinx-serialization
    // is approximated (its generated members are omitted); other plugins change the JVM ABI in
    // ways the emitter does not reproduce, so they are rejected.
    for plugin in &project.sessions[0].plugins {
        if *plugin == ktrs_project::KnownPlugin::KotlinxSerialization {
            // An approximation: the classes are emitted without the members the plugin
            // generates; headers depending on those members fail (see headers_plugin_deps).
            eprintln!(
                "warning: kotlinx-serialization: generated $serializer classes, serialization constructors and write$Self are omitted from these headers"
            );
            continue;
        }
        if !matches!(plugin, ktrs_project::KnownPlugin::AllOpen | ktrs_project::KnownPlugin::NoArg) {
            return Err(format!(
                "experimental headers do not support compiler plugin {plugin:?}"
            ));
        }
    }
    let analysis = Analysis::load(project).map_err(|e| e.to_string())?;
    for file in &analysis.files {
        if let Some((_, message)) = file.tree.errors().next() {
            return Err(format!("{}: syntax error: {message}", file.path.display()));
        }
    }
    let resolver = Box::leak(Box::new(
        ktrs_resolve::session::resolver_with_binary_classpaths(&analysis)?,
    ));
    let phase = pipeline::with_big_stacks(|| {
        ktrs_resolve::phases::run_header_phases(resolver);
        let phase = pipeline::create_phase(resolver);
        let timings = pipeline::run_for(phase, true, &|_| false);
        if !timings.failures.is_empty() {
            return Err(timings
                .failures
                .iter()
                .map(|(file, message)| {
                    format!(
                        "{}: internal resolution error: {message}",
                        analysis.files[file.idx()].path.display()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"));
        }
        Ok(phase)
    })?;
    let files = analysis.files.iter().map(|f| f.id).collect::<Vec<_>>();
    let mut diagnostics = resolver.sink.take_sorted();
    diagnostics.extend(pipeline::collect_diagnostics(phase, &files));
    reject_errors(&analysis, &diagnostics)?;
    let mut classes =
        pipeline::with_big_stacks(|| ktrs_resolve::headers::emit(&analysis, phase, SessionId(0)))?;
    let mut diagnostics = resolver.sink.take_sorted();
    diagnostics.extend(pipeline::collect_diagnostics(phase, &files));
    reject_errors(&analysis, &diagnostics)?;
    let class_count = classes.len();
    let module_name = analysis.sessions[0]
        .session
        .compilation
        .module_name
        .as_deref()
        .unwrap_or("main");
    classes.push(module_mapping(module_name, &classes)?);
    publish(&output, &classes)?;
    eprintln!(
        "{} files, {} header classes in {:?}",
        analysis.files.len(),
        class_count,
        started.elapsed()
    );
    Ok(())
}

fn reject_errors(
    analysis: &Analysis,
    diagnostics: &[ktrs_resolve::diagnostics::Diagnostic],
) -> Result<(), String> {
    let errors = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| {
            format!(
                "{}: {} {}",
                analysis.files[d.file.idx()].path.display(),
                d.factory,
                d.args.join(", ")
            )
        })
        .collect::<Vec<_>>();
    if !errors.is_empty() {
        return Err(errors.join("\n"));
    }
    Ok(())
}

fn load_compilation(path: &Path, task: Option<&str>) -> Result<Compilation, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if text.trim_start().starts_with('{') {
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        if value.get("compilations").is_some() {
            let model: GradleModel = serde_json::from_value(value).map_err(|e| e.to_string())?;
            let mut matches = Vec::new();
            for entry in model.compilations {
                let (project, name) = match &entry {
                    CompilationEntry::Ok(c) => (&c.project, &c.task),
                    CompilationEntry::Failed(c) => (&c.project, &c.task),
                };
                let full = format!("{}:{}", project.trim_end_matches(':'), name);
                if task.is_none_or(|t| t == full) {
                    match entry {
                        CompilationEntry::Ok(c) => matches.push(c),
                        CompilationEntry::Failed(c) => {
                            return Err(format!("{full}: model export failed: {}", c.error))
                        }
                    }
                }
            }
            if matches.len() != 1 {
                return Err(format!("expected exactly one compilation, found {}; select its full task path with --task", matches.len()));
            }
            return Ok(matches.remove(0));
        }
        let c: Compilation = serde_json::from_value(value).map_err(|e| e.to_string())?;
        if task.is_some_and(|t| t != format!("{}:{}", c.project.trim_end_matches(':'), c.task)) {
            return Err("--task does not match compilation input".into());
        }
        return Ok(c);
    }
    if task.is_some() {
        return Err("--task applies to JSON compilation inputs only".into());
    }
    compiler_args(&text)
}

/// kotlinc argument-file quoting: whitespace separates words except inside single/double quotes;
/// a backslash escapes the next character inside quotes. Paths are relative to the invoking cwd.
fn words(text: &str) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    let mut word = String::new();
    let mut quote = None;
    let mut present = false;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if Some(c) == quote {
            quote = None;
        } else if quote.is_some() && c == '\\' {
            word.push(chars.next().ok_or("trailing escape in argument file")?);
        } else if quote.is_none() && (c == '\'' || c == '"') {
            quote = Some(c);
            present = true;
        } else if quote.is_none() && c.is_whitespace() {
            if present {
                result.push(std::mem::take(&mut word));
                present = false;
            }
        } else {
            word.push(c);
            present = true;
        }
    }
    if quote.is_some() {
        return Err("unclosed quote in argument file".into());
    }
    if present {
        result.push(word);
    }
    Ok(result)
}

fn compiler_args(text: &str) -> Result<Compilation, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let absolute = |s: &str| {
        let p = PathBuf::from(s);
        if p.is_absolute() {
            p
        } else {
            cwd.join(p)
        }
    };
    let mut c = Compilation {
        project: ":".into(),
        project_dir: cwd.clone(),
        task: "compileKotlin".into(),
        module_name: None,
        sources: vec![],
        libraries: vec![],
        friend_paths: vec![],
        destination: cwd.join("build/headers"),
        outputs: vec![],
        language_version: None,
        api_version: None,
        jvm_target: None,
        opt_in: vec![],
        free_compiler_args: vec![],
        java_parameters: false,
        plugin_classpath: vec![],
        plugin_options: vec![],
        ksp_output_dirs: vec![],
    };
    let args = words(text)?;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-cp" | "-classpath" => {
                let value = it.next().ok_or_else(|| format!("missing value for {arg}"))?;
                c.libraries.extend(std::env::split_paths(value).map(|p| absolute(&p.to_string_lossy())));
            }
            "-module-name" => c.module_name = Some(it.next().ok_or("missing -module-name")?.clone()),
            "-jvm-target" => c.jvm_target = Some(it.next().ok_or("missing -jvm-target")?.clone()),
            "-language-version" => c.language_version = Some(it.next().ok_or("missing -language-version")?.clone()),
            "-api-version" => c.api_version = Some(it.next().ok_or("missing -api-version")?.clone()),
            "-java-parameters" => c.java_parameters = true,
            "-no-stdlib" | "-no-reflect" | "-Xheader-mode" => {},
            a if a.starts_with("-Xfriend-paths=") => c.friend_paths.extend(a[15..].split(',').map(absolute)),
            a if a.starts_with("-opt-in=") => c.opt_in.extend(a[8..].split(',').map(str::to_owned)),
            a if !a.starts_with('-') && (a.ends_with(".kt") || a.ends_with(".java")) => c.sources.push(absolute(a)),
            _ => return Err(format!("unsupported header compiler argument: {arg}; use a JSON compilation for Gradle inputs")),
        }
    }
    if c.sources.is_empty() {
        return Err("argument file contains no source files".into());
    }
    Ok(c)
}

/// Package-part discovery is separate from class metadata: kotlinc uses this index to
/// locate top-level functions/properties/typealiases in dependency directories.
fn module_mapping(
    module_name: &str,
    classes: &[(String, Vec<u8>)],
) -> Result<(String, Vec<u8>), String> {
    use ktrs_jvm::metadata::module_mapping::{write_module_mapping, Module, PackagePartsProto};
    use ktrs_jvm::{
        classfile::ClassFile,
        metadata::{KotlinClassHeader, KotlinClassKind},
    };
    use std::collections::BTreeMap;
    if module_name.is_empty() || module_name.contains(['/', '\\']) {
        return Err("module name must be nonempty and contain no path separators".into());
    }
    let mut packages = BTreeMap::<String, PackagePartsProto>::new();
    let mut module = Module {
        string_table: Some(Default::default()),
        qualified_name_table: Some(Default::default()),
        ..Default::default()
    };
    for (_, bytes) in classes {
        let class = ClassFile::parse(bytes).map_err(|e| e.to_string())?;
        let Some(header) = KotlinClassHeader::read(&class) else {
            continue;
        };
        if !matches!(
            header.kind,
            KotlinClassKind::FileFacade | KotlinClassKind::MultifileClassPart
        ) {
            continue;
        }
        let (jvm_package, name) = class
            .this_class
            .rsplit_once('/')
            .unwrap_or(("", class.this_class.as_ref()));
        let jvm_package = jvm_package.replace('/', ".");
        let package = header
            .package_name
            .as_deref()
            .unwrap_or(&jvm_package)
            .to_owned();
        let parts = packages
            .entry(package.clone())
            .or_insert_with(|| PackagePartsProto {
                package_fq_name: package.clone(),
                ..Default::default()
            });
        let facade_id = if let Some(facade) = header
            .extra_string
            .filter(|_| header.kind == KotlinClassKind::MultifileClassPart)
        {
            let short = facade
                .rsplit('/')
                .next()
                .ok_or("invalid multifile facade name")?;
            match parts
                .multifile_facade_short_name
                .iter()
                .position(|s| s == short)
            {
                Some(index) => index as i32 + 1,
                None => {
                    parts.multifile_facade_short_name.push(short.to_owned());
                    parts.multifile_facade_short_name.len() as i32
                }
            }
        } else {
            0
        };
        if package == jvm_package {
            parts.short_class_name.push(name.to_owned());
            parts.multifile_facade_short_name_id.push(facade_id);
        } else {
            let package_id = match module
                .jvm_package_name
                .iter()
                .position(|s| s == &jvm_package)
            {
                Some(index) => index,
                None => {
                    module.jvm_package_name.push(jvm_package);
                    module.jvm_package_name.len() - 1
                }
            };
            parts
                .class_with_jvm_package_name_short_name
                .push(name.to_owned());
            parts
                .class_with_jvm_package_name_package_id
                .push(package_id as i32);
            parts
                .class_with_jvm_package_name_multifile_facade_short_name_id
                .push(facade_id);
        }
    }
    for (_, mut parts) in packages {
        while parts.multifile_facade_short_name_id.last() == Some(&0) {
            parts.multifile_facade_short_name_id.pop();
        }
        while parts
            .class_with_jvm_package_name_multifile_facade_short_name_id
            .last()
            == Some(&0)
        {
            parts
                .class_with_jvm_package_name_multifile_facade_short_name_id
                .pop();
        }
        module.package_parts.push(parts);
    }
    let bytes = write_module_mapping(&[2, 4, 0], false, &module).map_err(|e| e.to_string())?;
    Ok((format!("META-INF/{module_name}.kotlin_module"), bytes))
}

const MANIFEST: &str = ".ktrs-headers.json";

/// Replace only a dedicated header directory, after every class has been generated successfully.
/// The ownership manifest prevents accidentally deleting a compilation's real class output.
fn publish(out: &Path, classes: &[(String, Vec<u8>)]) -> Result<(), String> {
    use std::collections::BTreeSet;
    let names = classes
        .iter()
        .map(|(name, _)| name.clone())
        .collect::<BTreeSet<_>>();
    if names.len() != classes.len() {
        return Err("duplicate JVM class name in compilation".into());
    }
    for name in &names {
        if !(name.ends_with(".class")
            || (name.starts_with("META-INF/") && name.ends_with(".kotlin_module")))
            || Path::new(name)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("invalid header output path: {name}"));
        }
    }
    if out.exists() {
        if !out.is_dir() || out.is_symlink() {
            return Err(format!("{} is not a header directory", out.display()));
        }
        let old: Vec<String> = match std::fs::read(out.join(MANIFEST)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("invalid header manifest: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut entries = std::fs::read_dir(out).map_err(|e| e.to_string())?;
                if entries
                    .next()
                    .transpose()
                    .map_err(|e| e.to_string())?
                    .is_some()
                {
                    return Err(format!(
                        "refusing to replace unowned output {}",
                        out.display()
                    ));
                }
                vec![]
            }
            Err(e) => return Err(format!("{}: {e}", out.display())),
        };
        let allowed: BTreeSet<_> = old
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(MANIFEST))
            .collect();
        fn verify(dir: &Path, root: &Path, allowed: &BTreeSet<&str>) -> Result<(), String> {
            for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let p = entry.path();
                let kind = entry.file_type().map_err(|e| e.to_string())?;
                if kind.is_dir() {
                    verify(&p, root, allowed)?;
                } else if !kind.is_file()
                    || !allowed.contains(
                        p.strip_prefix(root)
                            .map_err(|e| e.to_string())?
                            .to_string_lossy()
                            .as_ref(),
                    )
                {
                    return Err(format!(
                        "refusing to replace unowned output file {}",
                        p.display()
                    ));
                }
            }
            Ok(())
        }
        verify(out, out, &allowed)?;
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let stem = out
        .file_name()
        .ok_or("output must name a dedicated directory")?
        .to_string_lossy();
    let stage = parent.join(format!(".{stem}.ktrs-stage-{}", std::process::id()));
    let backup = parent.join(format!(".{stem}.ktrs-backup-{}", std::process::id()));
    std::fs::create_dir(&stage).map_err(|e| format!("{}: {e}", stage.display()))?;
    let write_result = (|| {
        for (name, bytes) in classes {
            let path = stage.join(name);
            std::fs::create_dir_all(path.parent().ok_or("invalid class output")?)
                .map_err(|e| e.to_string())?;
            std::fs::write(path, bytes).map_err(|e| e.to_string())?;
        }
        std::fs::write(
            stage.join(MANIFEST),
            serde_json::to_vec(&names).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    })();
    if let Err(e) = write_result {
        std::fs::remove_dir_all(&stage)
            .map_err(|cleanup| format!("{e}; cleanup failed: {cleanup}"))?;
        return Err(e);
    }
    let existed = out.exists();
    if existed {
        std::fs::rename(out, &backup).map_err(|e| e.to_string())?;
    }
    if let Err(e) = std::fs::rename(&stage, out) {
        if existed {
            std::fs::rename(&backup, out)
                .map_err(|restore| format!("{e}; restore failed: {restore}"))?;
        }
        return Err(e.to_string());
    }
    if existed {
        std::fs::remove_dir_all(backup).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn argfile_preserves_quotes_and_rejects_unknown_flags() {
        assert_eq!(
            words("-cp 'a b.jar' \"file name.kt\"").unwrap(),
            vec!["-cp", "a b.jar", "file name.kt"]
        );
        assert!(words("'unterminated").is_err());
        assert!(compiler_args("-Xunknown A.kt").is_err());
        let c = compiler_args("-no-stdlib -cp 'a b.jar' -module-name demo A.kt").unwrap();
        assert_eq!(c.module_name.as_deref(), Some("demo"));
        assert_eq!(c.libraries.len(), 1);
    }
    #[test]
    fn selects_exact_compilation_without_reading_upstream_sources() {
        let root = std::env::temp_dir().join(format!("ktrs-header-select-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("model.json");
        let compilation = |project: &str, task: &str| {
            serde_json::json!({
                "project": project, "projectDir": root, "task": task, "sources": [],
                "libraries": [], "friendPaths": [], "destination": root.join(task)
            })
        };
        std::fs::write(
            &path,
            serde_json::to_vec(&serde_json::json!({
                "rootDir": root, "gradleVersion": "test", "compilations": [
                    compilation(":lib", "compileKotlin"), compilation(":app", "compileKotlin")
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(load_compilation(&path, None).is_err());
        assert_eq!(
            load_compilation(&path, Some(":app:compileKotlin"))
                .unwrap()
                .project,
            ":app"
        );
        assert!(load_compilation(&path, Some(":absent:compileKotlin")).is_err());
        std::fs::write(
            &path,
            serde_json::to_vec(&compilation(":lib", "compileKotlin")).unwrap(),
        )
        .unwrap();
        assert_eq!(load_compilation(&path, None).unwrap().project, ":lib");
        assert!(load_compilation(&path, Some(":app:compileKotlin")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn replacement_removes_stale_classes_and_preserves_unowned_outputs() {
        let root = std::env::temp_dir().join(format!("ktrs-header-publish-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let out = root.join("headers");
        std::fs::create_dir(&out).unwrap();
        publish(&out, &[("p/A.class".into(), vec![1])]).unwrap();
        publish(&out, &[("p/B.class".into(), vec![2])]).unwrap();
        assert!(!out.join("p/A.class").exists());
        assert_eq!(std::fs::read(out.join("p/B.class")).unwrap(), vec![2]);
        std::fs::write(out.join("real.class"), [3]).unwrap();
        assert!(publish(&out, &[]).is_err());
        assert_eq!(std::fs::read(out.join("real.class")).unwrap(), vec![3]);
        assert!(publish(&root.join("invalid"), &[("../bad.class".into(), vec![])]).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
