//! Reader for the Kotlin compiler's diagnostic test data format
//! (compiler/testData/diagnostics, see its ReadMe.md): multi-file test sources with
//! `// FILE:` / `// MODULE:` sections, directives, and `<!DIAGNOSTIC(args)!>text<!>` markup.

/// One expected (or actual) diagnostic: name, optional rendered arguments, and the byte
/// range in the markup-free file text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Diag {
    pub file: usize,
    pub start: u32,
    pub end: u32,
    pub name: String,
    /// `Some(args)` when the markup specified arguments (`<!NAME("a; b")!>`).
    pub args: Option<String>,
}

#[derive(Clone, Debug)]
pub struct TestFile {
    pub name: String,
    /// Module the file belongs to (`// MODULE: m1(m2)`), if any.
    pub module: Option<String>,
    /// Source text without diagnostic markup.
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct Module {
    pub name: String,
    pub dependencies: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TestCase {
    pub files: Vec<TestFile>,
    pub modules: Vec<Module>,
    /// Directives (`// NAME: value` or `// NAME`) from the beginning of any file section.
    pub directives: Vec<(String, String)>,
    pub expected: Vec<Diag>,
}

impl TestCase {
    pub fn directive(&self, name: &str) -> Option<&str> {
        self.directives.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
    pub fn has_directive(&self, name: &str) -> bool {
        self.directive(name).is_some()
    }
}

#[derive(Debug)]
pub struct MarkupError(pub String);

/// Parse a test file.
pub mod shard;

pub fn parse_test(source: &str, default_name: &str) -> Result<TestCase, MarkupError> {
    let mut case = TestCase::default();
    // Split into sections at `// FILE:` lines; text before the first FILE belongs to the first
    // file (`TestFiles.createTestFiles`: the first file starts at offset 0), or, without FILE
    // directives, to an implicit file named after the test.
    let mut sections: Vec<(String, Option<String>, String)> = Vec::new();
    let mut cur_name = default_name.to_owned();
    let mut cur_module: Option<String> = None;
    let mut cur_text = String::new();
    let mut seen_file = false;
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim_end();
        if let Some(rest) = trimmed.strip_prefix("// MODULE:") {
            if seen_file || !only_comments(&cur_text) {
                sections.push((std::mem::take(&mut cur_name), cur_module.clone(), std::mem::take(&mut cur_text)));
                cur_name = default_name.to_owned();
                seen_file = false;
            }
            let spec = rest.trim();
            let (name, deps) = match spec.find('(') {
                Some(i) => (spec[..i].trim(), spec[i + 1..].trim_end_matches(')').split(',').map(|d| d.trim().to_owned()).filter(|d| !d.is_empty()).collect()),
                None => (spec, Vec::new()),
            };
            let name = name.split_whitespace().next().unwrap_or("").to_owned();
            case.modules.push(Module { name: name.clone(), dependencies: deps });
            cur_module = Some(name);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("// FILE:") {
            if seen_file {
                sections.push((std::mem::take(&mut cur_name), cur_module.clone(), std::mem::take(&mut cur_text)));
            }
            cur_name = rest.trim().to_owned();
            seen_file = true;
            continue;
        }
        // `RegisteredDirectivesParser.DIRECTIVE_PATTERN`: `^//\s*([A-Z0-9_]+)(:[ \t]*(.*))? *$`
        // (`//WITH_STDLIB` is a directive too).
        if let Some(rest) = trimmed.strip_prefix("//").map(str::trim_start) {
            if let Some(colon) = rest.find(':') {
                let name = &rest[..colon];
                if !name.is_empty() && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit()) {
                    case.directives.push((name.to_owned(), rest[colon + 1..].trim().to_owned()));
                }
            } else if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit()) {
                case.directives.push((rest.to_owned(), String::new()));
            }
        }
        cur_text.push_str(line);
    }
    sections.push((cur_name, cur_module, cur_text));
    for (name, module, text) in sections {
        let file_idx = case.files.len();
        let (clean, diags) = strip_markup(&text, file_idx)?;
        case.expected.extend(diags);
        case.files.push(TestFile { name, module, text: clean });
    }
    case.expected.sort();
    Ok(case)
}

/// Text before a `// MODULE:` that holds only directives/comments is not a file.
fn only_comments(text: &str) -> bool {
    text.lines().all(|l| {
        let t = l.trim();
        t.is_empty() || t.starts_with("//")
    })
}

/// Remove `<!...!>` / `<!>` markup, returning clean text and the diagnostics.
pub fn strip_markup(text: &str, file: usize) -> Result<(String, Vec<Diag>), MarkupError> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut diags = Vec::new();
    // Stack of open markers: (start offset in clean text, diagnostics).
    let mut stack: Vec<(u32, Vec<(String, Option<String>)>)> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'<' && bytes.get(i + 1) == Some(&b'!') {
            if bytes.get(i + 2) == Some(&b'>') {
                let (start, names) = stack.pop().ok_or_else(|| MarkupError(format!("unmatched <!> at {i}")))?;
                let end = out.len() as u32;
                for (name, args) in names {
                    diags.push(Diag { file, start, end, name, args });
                }
                i += 3;
                continue;
            }
            // Opening marker `<!A, B("x")!>`; find the closing `!>` outside of quotes.
            let mut j = i + 2;
            let mut in_str = false;
            while j + 1 < bytes.len() {
                match bytes[j] {
                    b'"' => in_str = !in_str,
                    b'\\' if in_str => j += 1,
                    b'!' if !in_str && bytes[j + 1] == b'>' => break,
                    _ => {}
                }
                j += 1;
            }
            if j + 1 >= bytes.len() {
                return Err(MarkupError(format!("unterminated marker at {i}")));
            }
            let inner = &text[i + 2..j];
            stack.push((out.len() as u32, parse_marker_list(inner)));
            i = j + 2;
            continue;
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    if !stack.is_empty() {
        return Err(MarkupError("unclosed diagnostic marker".into()));
    }
    Ok((out, diags))
}

fn parse_marker_list(inner: &str) -> Vec<(String, Option<String>)> {
    let mut v = Vec::new();
    let b = inner.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len() && (b[i] == b',' || b[i] == b' ') {
            i += 1;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.' || b[i] == b':') {
            i += 1;
        }
        if start == i {
            break;
        }
        let name = inner[start..i].to_owned();
        let mut args = None;
        if i < b.len() && b[i] == b'(' {
            // ("...") possibly with escaped quotes.
            let mut j = i + 1;
            let mut in_str = false;
            let mut depth = 1;
            while j < b.len() {
                match b[j] {
                    b'"' => in_str = !in_str,
                    b'\\' if in_str => j += 1,
                    b'(' if !in_str => depth += 1,
                    b')' if !in_str => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            let raw = inner[i + 1..j.min(b.len())].trim();
            args = Some(raw.strip_prefix('"').and_then(|r| r.strip_suffix('"')).unwrap_or(raw).to_owned());
            i = j + 1;
        }
        // `{LT}`, `{PSI}`, `{JVM}`, ...: the configurations a diagnostic is reported in. A
        // released kotlinc parses with the light tree: a diagnostic of the PSI parser only is
        // not expected. The list goes on after the tag.
        let mut psi_only = false;
        if i < b.len() && b[i] == b'{' {
            let end = inner[i..].find('}').map_or(b.len(), |k| i + k);
            let mut tags = inner[i + 1..end].split(';').map(str::trim).filter(|t| !t.is_empty()).peekable();
            psi_only = tags.peek().is_some() && tags.all(|t| t == "PSI");
            i = (end + 1).min(b.len());
        }
        if psi_only {
            continue;
        }
        v.push((name, args));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup() {
        let src = "// LANGUAGE: +Foo\n// FILE: a.kt\nfun f() = <!TYPE_MISMATCH(\"String; Nothing\")!>\"OK\"<!>\nval x = <!A, B!>y<!>\n// FILE: b.kt\n<!UNRESOLVED_REFERENCE!>z<!>\n";
        let c = parse_test(src, "t.kt").unwrap();
        assert_eq!(c.files.len(), 2);
        assert_eq!(c.files[0].name, "a.kt");
        assert_eq!(c.directive("LANGUAGE"), Some("+Foo"));
        assert!(c.files[0].text.contains("fun f() = \"OK\""));
        assert_eq!(c.expected.len(), 4);
        let tm = c.expected.iter().find(|d| d.name == "TYPE_MISMATCH").unwrap();
        assert_eq!(tm.args.as_deref(), Some("String; Nothing"));
        assert_eq!(&c.files[0].text[tm.start as usize..tm.end as usize], "\"OK\"");
        let z = c.expected.iter().find(|d| d.name == "UNRESOLVED_REFERENCE").unwrap();
        assert_eq!(z.file, 1);
    }

    #[test]
    fn marker_tags() {
        let list = parse_marker_list("A{PSI}, B{LT}, C, D{PSI;PSI}, E{JVM}, F(\"y\"){LT}");
        let names: Vec<&str> = list.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["B", "C", "E", "F"]);
        assert_eq!(list[3].1.as_deref(), Some("y"));
    }

    #[test]
    fn whole_corpus_parses() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/kotlin/compiler/testData/diagnostics/tests");
        if !root.is_dir() {
            return;
        }
        let mut stack = vec![root];
        let (mut ok, mut total, mut diags) = (0, 0, 0);
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "kt") {
                    total += 1;
                    let s = std::fs::read_to_string(&p).unwrap();
                    match parse_test(&s, p.file_name().unwrap().to_str().unwrap()) {
                        Ok(c) => {
                            ok += 1;
                            diags += c.expected.len();
                        }
                        Err(e) => eprintln!("{}: {:?}", p.display(), e),
                    }
                }
            }
        }
        eprintln!("diagnostic tests: {ok}/{total} parsed, {diags} expected diagnostics");
        assert!(ok * 100 >= total * 99);
    }
}
