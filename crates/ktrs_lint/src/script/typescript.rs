//! Type stripping for TypeScript rule files: erases type-only syntax and keeps everything else
//! byte-for-byte (blanked with spaces, so positions in error messages stay valid), like
//! Node's `--experimental-strip-types`.
//!
//! Supported: type annotations on variables, parameters (also optional `x?:`) and return
//! types; `as T` / `satisfies T`; generic parameter lists of functions and classes;
//! `interface` and `type` declarations; `import type` / `export type`. Syntax that needs code
//! generation (enums, namespaces, parameter properties, decorators) is rejected with an error.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tok {
    Ident,
    Punct,
    Str,
    Num,
    Comment,
    Space,
}

/// Splits `src` into tokens (byte ranges). Template literals are single tokens (their
/// `${}` parts are kept verbatim), which is enough for type stripping.
fn tokenize(src: &str) -> Result<Vec<(Tok, usize, usize)>, String> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let start = i;
        let tok = if c.is_ascii_whitespace() {
            while i < b.len() && b[i].is_ascii_whitespace() {
                i += 1;
            }
            Tok::Space
        } else if src[i..].starts_with("//") {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            Tok::Comment
        } else if src[i..].starts_with("/*") {
            i = src[i + 2..].find("*/").map(|e| i + 2 + e + 2).ok_or("unterminated comment")?;
            Tok::Comment
        } else if c == b'"' || c == b'\'' || c == b'`' {
            i += 1;
            let mut depth = 0;
            while i < b.len() {
                if b[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if c == b'`' && src[i..].starts_with("${") {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if c == b'`' && depth > 0 && b[i] == b'}' {
                    depth -= 1;
                } else if b[i] == c && depth == 0 {
                    break;
                }
                i += 1;
            }
            if i >= b.len() {
                return Err(format!("unterminated string at offset {start}"));
            }
            i += 1;
            Tok::Str
        } else if c.is_ascii_digit() {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.' || b[i] == b'_') {
                i += 1;
            }
            Tok::Num
        } else if c.is_ascii_alphabetic() || c == b'_' || c == b'$' || c >= 0x80 {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$' || b[i] >= 0x80) {
                i += 1;
            }
            Tok::Ident
        } else {
            // `=>`, `?.`, `...` matter; other punctuation is single characters.
            i += if src[i..].starts_with("=>") || src[i..].starts_with("?.") { 2 } else if src[i..].starts_with("...") { 3 } else { 1 };
            Tok::Punct
        };
        out.push((tok, start, i));
    }
    Ok(out)
}

/// Returns `src` with TypeScript type syntax replaced by spaces.
pub fn strip(src: &str) -> Result<String, String> {
    let toks = tokenize(src)?;
    let text = |i: usize| &src[toks[i].1..toks[i].2];
    let code: Vec<usize> = (0..toks.len()).filter(|&i| !matches!(toks[i].0, Tok::Space | Tok::Comment)).collect();
    let mut erase: Vec<(usize, usize)> = Vec::new();
    let t = |k: usize| code.get(k).map(|&i| text(i)).unwrap_or("");
    // Skips a type starting at code index `k`; stops at depth 0 before one of `stops`.
    let skip_type = |mut k: usize, stops: &[&str]| -> usize {
        let mut depth = 0i32;
        while k < code.len() {
            let s = t(k);
            if depth == 0 && stops.contains(&s) {
                break;
            }
            match s {
                "(" | "[" | "{" | "<" => depth += 1,
                ")" | "]" | "}" | ">" => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            k += 1;
        }
        k
    };
    let span = |a: usize, b: usize| -> (usize, usize) { (toks[code[a]].1, if b > 0 { toks[code[b - 1]].2 } else { toks[code[a]].1 }) };
    // Parentheses: for each `(`, whether it opens a parameter list.
    let mut k = 0;
    // Open brackets: `(` of a parameter list is `true`, any other bracket `false`.
    let mut paren_is_params: Vec<bool> = Vec::new();
    let mut after_generics = usize::MAX;
    while k < code.len() {
        let s = t(k);
        match s {
            "enum" | "namespace" | "declare" | "abstract" if k + 1 < code.len() && toks[code[k + 1]].0 == Tok::Ident => {
                return Err(format!("`{s}` declarations are not supported in TypeScript rules (offset {})", toks[code[k]].1));
            }
            "@" => return Err(format!("decorators are not supported in TypeScript rules (offset {})", toks[code[k]].1)),
            "interface" if k + 1 < code.len() && toks[code[k + 1]].0 == Tok::Ident && (k == 0 || matches!(t(k - 1), ";" | "}" | "export")) => {
                // `interface X ... { ... }`
                let mut j = k;
                while j < code.len() && t(j) != "{" {
                    j += 1;
                }
                let mut depth = 0;
                while j < code.len() {
                    match t(j) {
                        "{" => depth += 1,
                        "}" => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let from = if k > 0 && t(k - 1) == "export" { k - 1 } else { k };
                erase.push(span(from, j + 1));
                k = j + 1;
                continue;
            }
            "type" if k + 1 < code.len() && (toks[code[k + 1]].0 == Tok::Ident || t(k + 1) == "{") && (k == 0 || matches!(t(k - 1), ";" | "}" | "export" | "import")) => {
                let from = if k > 0 && matches!(t(k - 1), "export" | "import") { k - 1 } else { k };
                let mut j = k;
                let mut depth = 0;
                while j < code.len() {
                    match t(j) {
                        "(" | "[" | "{" | "<" => depth += 1,
                        ")" | "]" | "}" | ">" => depth -= 1,
                        ";" if depth == 0 => break,
                        _ => {}
                    }
                    j += 1;
                }
                erase.push(span(from, (j + 1).min(code.len())));
                k = j + 1;
                continue;
            }
            "(" => {
                // A parameter list: after `function name`, `function`, a method name in a class or
                // object (`name(` followed later by `{`), or an arrow function `(...) =>`.
                let mut depth = 0;
                let mut j = k;
                while j < code.len() {
                    match t(j) {
                        "(" => depth += 1,
                        ")" => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let after = t(j + 1);
                let arrow_with_return_type = after == ":" && t(skip_type(j + 2, &["=>", "{", ";", ")"])) == "=>";
                let is_params = after == "=>" || arrow_with_return_type || k == after_generics || after == "{" && k > 0 && toks[code[k - 1]].0 == Tok::Ident && !matches!(t(k - 1), "if" | "for" | "while" | "switch" | "catch" | "with")
                    || (after == ":" && (k > 0 && (toks[code[k - 1]].0 == Tok::Ident || t(k - 1) == "function")))
                    || (k > 0 && t(k - 1) == "function")
                    || (k > 1 && t(k - 2) == "function");
                paren_is_params.push(is_params);
                if is_params && after == ":" {
                    // Return type: up to `{` or `=>`.
                    let end = skip_type(j + 2, &["{", "=>"]);
                    erase.push(span(j + 1, end));
                }
            }
            ")" => {
                paren_is_params.pop();
            }
            "{" | "[" => paren_is_params.push(false),
            "}" | "]" => {
                paren_is_params.pop();
            }
            "<" if k > 0 && (t(k - 1) == "function" || (k > 1 && matches!(t(k - 2), "function" | "class")) || (toks[code[k - 1]].0 == Tok::Ident && t(k + 1) != "" && is_generic_params(&code, &|x| t(x), k))) => {
                // Generic parameter list of a function or class.
                let mut depth = 0;
                let mut j = k;
                while j < code.len() {
                    match t(j) {
                        "<" => depth += 1,
                        ">" => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                erase.push(span(k, j + 1));
                k = j + 1;
                after_generics = k;
                continue;
            }
            ":" => {
                let in_params = paren_is_params.last().copied().unwrap_or(false);
                let prev = t(k.wrapping_sub(1));
                let is_declaration = k >= 2 && matches!(t(k - 2), "let" | "const" | "var");
                let is_param = in_params && (k >= 1 && (toks[code[k - 1]].0 == Tok::Ident || prev == "?" || prev == "]" || prev == "}"));
                if is_declaration || is_param {
                    let mut from = k;
                    if prev == "?" && is_param {
                        from = k - 1;
                    }
                    let end = skip_type(k + 1, &[",", ")", "=", ";", "{"]);
                    erase.push(span(from, end));
                    k = end;
                    continue;
                }
            }
            "as" | "satisfies" if k > 0 && !matches!(toks[code[k - 1]].0, Tok::Punct) || (k > 0 && matches!(t(k - 1), ")" | "]" | "}")) => {
                // `import { a as b }` / `export { a as b }`: the enclosing brace follows the keyword.
                let mut depth = 0;
                let mut open = None;
                for x in (0..k).rev() {
                    match t(x) {
                        "}" => depth += 1,
                        "{" if depth == 0 => {
                            open = Some(x);
                            break;
                        }
                        "{" => depth -= 1,
                        ";" if depth == 0 => break,
                        _ => {}
                    }
                }
                let in_import = open.is_some_and(|o| o > 0 && matches!(t(o - 1), "import" | "export" | "type"));
                if !in_import && toks[code[k]].0 == Tok::Ident {
                    let end = skip_type(k + 1, &[",", ")", ";", "]", "}", "?", ":", "=="]);
                    erase.push(span(k, end));
                    k = end;
                    continue;
                }
            }
            "!" if k > 0 && matches!(toks[code[k - 1]].0, Tok::Ident) && matches!(t(k + 1), "." | ")" | ";" | "," | "]" | "}" | "") => {
                // Non-null assertion `x!.y`.
                erase.push(span(k, k + 1));
            }
            _ => {}
        }
        k += 1;
    }
    let mut out: Vec<u8> = src.as_bytes().to_vec();
    for (a, b) in erase {
        for c in &mut out[a..b] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    }
    String::from_utf8(out).map_err(|e| e.to_string())
}

/// `name<T, U>(`: a generic parameter list directly followed by a parameter list.
fn is_generic_params<'s>(code: &[usize], t: &dyn Fn(usize) -> &'s str, k: usize) -> bool {
    let mut depth = 0;
    let mut j = k;
    while j < code.len() && j < k + 64 {
        match t(j) {
            "<" => depth += 1,
            ">" => {
                depth -= 1;
                if depth == 0 {
                    return t(j + 1) == "(" && j + 1 < code.len();
                }
            }
            ";" | "{" | "}" | "=" => return false,
            _ => {}
        }
        j += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    fn s(src: &str) -> String {
        super::strip(src).expect("strip").split_whitespace().collect::<Vec<_>>().join("")
    }

    #[test]
    fn annotations_are_removed() {
        assert_eq!(s("const x: number = 1;"), "constx=1;");
        assert_eq!(s("function f(a: string, b?: Map<string, number[]>): boolean { return true }"), "functionf(a,b){returntrue}");
        assert_eq!(s("const g = (n: Node, ctx: Ctx): void => { ctx.report(n) }"), "constg=(n,ctx)=>{ctx.report(n)}");
        assert_eq!(s("const o = { a: 1, b: x ? y : z };"), "consto={a:1,b:x?y:z};");
        assert_eq!(s("visit: { CALL_EXPRESSION(node: Node, ctx: Ctx) { f(node) } }"), "visit:{CALL_EXPRESSION(node,ctx){f(node)}}");
    }

    #[test]
    fn declarations_and_casts_are_removed() {
        assert_eq!(s("import type { Rule } from \"ktrs\";\ninterface A { x: number }\ntype B = A | null;\nconst y = z as B;"), "consty=z;");
        assert_eq!(s("function id<T>(x: T): T { return x! }"), "functionid(x){returnx}");
        assert_eq!(s("import { a as b } from \"m\";"), "import{aasb}from\"m\";");
    }

    #[test]
    fn unsupported_syntax_is_rejected() {
        assert!(super::strip("enum E { A }").is_err());
        assert!(super::strip("@dec class A {}").is_err());
    }
}
