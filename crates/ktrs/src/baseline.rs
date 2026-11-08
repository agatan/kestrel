//! detekt baselines (`baseline.xml`): findings whose baseline id is listed are not reported.
//!
//! Port of detekt-core/src/main/kotlin/dev/detekt/core/baseline (DefaultBaseline,
//! BaselineFormat reading; Copyright detekt contributors, Apache License 2.0; modified:
//! translated to Rust). Creating or updating baselines is not supported.

use std::path::Path;

use rustc_hash::FxHashSet;

/// The ids of `<ManuallySuppressedIssues>` and `<CurrentIssues>` (`DefaultBaseline.contains`).
pub fn load(path: &Path) -> Result<FxHashSet<String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn parse(text: &str) -> Result<FxHashSet<String>, String> {
    if !text.contains("<SmellBaseline") {
        return Err("not a detekt baseline (no <SmellBaseline> element)".to_owned());
    }
    let mut ids = FxHashSet::default();
    let mut rest = text;
    while let Some(open) = rest.find("<ID>") {
        let after = &rest[open + 4..];
        let close = after.find("</ID>").ok_or_else(|| "unterminated <ID>".to_owned())?;
        ids.insert(unescape(&after[..close])?);
        rest = &after[close + 5..];
    }
    Ok(ids)
}

/// XML character data: predefined entities and character references.
fn unescape(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let semi = after.find(';').ok_or_else(|| format!("unterminated entity in `{s}`"))?;
        let entity = &after[..semi];
        let c = match entity {
            "lt" => '<',
            "gt" => '>',
            "amp" => '&',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = match entity.strip_prefix("#x").or_else(|| entity.strip_prefix("#X")) {
                    Some(hex) => u32::from_str_radix(hex, 16),
                    None => entity.strip_prefix('#').ok_or(()).map_err(|_| format!("unknown entity &{entity};"))?.parse(),
                };
                code.ok().and_then(char::from_u32).ok_or_else(|| format!("invalid character reference &{entity};"))?
            }
        };
        out.push(c);
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_both_issue_lists_and_unescapes() {
        let ids = parse("<?xml version='1.0' encoding='utf-8'?>\n<SmellBaseline>\n  <ManuallySuppressedIssues>\n    <ID>A:F.kt:x</ID>\n  </ManuallySuppressedIssues>\n  <CurrentIssues>\n    <ID>B:F.kt:C$fun f: List&lt;Int&gt; &amp; &quot;s&quot; &#39;</ID>\n  </CurrentIssues>\n</SmellBaseline>\n").unwrap();
        assert!(ids.contains("A:F.kt:x"));
        assert!(ids.contains("B:F.kt:C$fun f: List<Int> & \"s\" '"));
        assert_eq!(ids.len(), 2);
    }

    #[test]
    fn rejects_other_files() {
        assert!(parse("<checkstyle/>").is_err());
    }
}
