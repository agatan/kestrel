//! Java model dumps for the Go rewrite's differential tests: `render_class` of listed classes
//! of a session over a classpath (one root path per line) and Java sources (one path per line).

use std::sync::Arc;

use ktrs_java::{render::render_class, JavaModelSession, JavaSourceFile};
use ktrs_jvm::{Classpath, ClasspathOptions};
use ktrs_sema::name::ClassId;

pub fn session(roots: &[String], sources: &[String]) -> JavaModelSession {
    let classpath = Classpath::new(roots.iter().map(std::path::PathBuf::from), ClasspathOptions::default());
    let sources = sources.iter().map(|p| JavaSourceFile { path: p.into(), text: None }).collect();
    JavaModelSession::new(classpath, sources, None)
}

/// `== <id>` then the rendered class, `absent` or `error`, per class id (`a/b/C.D`).
pub fn dump(session: &JavaModelSession, ids: &[String]) -> String {
    let mut out = String::new();
    for id in ids {
        out.push_str("== ");
        out.push_str(id);
        out.push('\n');
        match session.find_class(ClassId::from_string(id)) {
            Ok(Some(c)) => out.push_str(&render_class(&c)),
            Ok(None) => out.push_str("absent\n"),
            Err(_) => out.push_str("error\n"),
        }
    }
    out
}

/// Builds every listed class in a fresh session; the number of classes found.
pub fn build_all(roots: &[String], sources: &[String], ids: &[String]) -> usize {
    let s = session(roots, sources);
    let mut found = 0;
    for id in ids {
        if let Ok(Some(c)) = s.find_class(ClassId::from_string(id)) {
            std::hint::black_box(Arc::as_ptr(&c));
            found += 1;
        }
    }
    found
}
