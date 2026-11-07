//! Helpers shared by the style rule ports (part 3).

use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::rule::RuleMeta;
use crate::rules::detekt::common::invalid_config;

/// `KtClassOrObject.isLocal` (`KtPsiUtil.getEnclosingElementForLocalDeclaration(...) != null` for a
/// class or object): declared inside a block, initializer, function, property, parameter or
/// argument, but not directly in a script.
pub fn is_local_class_or_object(t: &SyntaxTree, class: NodeId) -> bool {
    let mut current = t.parent(class);
    while let Some(c) = current {
        let parent = t.parent(c);
        if parent.is_some_and(|p| t.kind(p) == SCRIPT) {
            return false;
        }
        if matches!(t.kind(c), BLOCK | CLASS_INITIALIZER | PROPERTY | FUN | SECONDARY_CONSTRUCTOR | VALUE_PARAMETER | VALUE_ARGUMENT) {
            return true;
        }
        current = parent;
    }
    false
}

/// detekt-metrics `linesOfCode() > 1`: the non-whitespace, non-comment tokens of `id` start on more
/// than one line.
pub fn spans_multiple_code_lines(t: &SyntaxTree, id: NodeId) -> bool {
    let mut code_tokens = t.descendants(id).filter(|d| {
        let k = t.kind(*d);
        k.is_token() && !k.is_trivia()
    });
    let Some(first) = code_tokens.next() else { return false };
    let Some(last) = code_tokens.last() else { return false };
    t.text()[t.node(first).start as usize..t.node(last).start as usize].contains('\n')
}

/// `BracePolicy` of BracesOnIfStatements / BracesOnWhenStatements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BracePolicy {
    Always,
    Consistent,
    Necessary,
    Never,
}

impl BracePolicy {
    /// `config(default) { BracePolicy.getValue(it) }`.
    pub fn from_config(meta: &RuleMeta, config: &Config, key: &str, default: &str) -> BracePolicy {
        match config.str_or(key, default).as_str() {
            "always" => BracePolicy::Always,
            "consistent" => BracePolicy::Consistent,
            "necessary" => BracePolicy::Necessary,
            "never" => BracePolicy::Never,
            other => invalid_config(meta, key, format!("Unknown value {other}, allowed values are: Always|Consistent|Necessary|Never")),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use crate::rule::RuleProvider;
    use crate::rules::detekt::test_util::{lint_with, text_locations};

    /// The spec's `String.invoke(ordinal)`: range of the `ordinal`-th (1-based) occurrence.
    pub fn occurrence(code: &str, needle: &str, ordinal: usize) -> (u32, u32) {
        let start = (0..code.len())
            .filter(|i| code.is_char_boundary(*i) && code[*i..].starts_with(needle))
            .nth(ordinal.checked_sub(1).expect("ordinal >= 1"))
            .unwrap_or_else(|| panic!("There's no {ordinal}. occurrence of '{needle}' in '{code}'"));
        (start as u32, (start + needle.len()) as u32)
    }

    /// The specs' `testCombinations`: lint `fun f() { $code }` for every policy combination
    /// (`*` = all policies) and expect exactly `locations` (relative to `code`).
    pub fn test_brace_combinations(
        provider: fn() -> RuleProvider,
        single_line: &str,
        multi_line: &str,
        code: &str,
        locations: &[(&str, usize)],
    ) {
        const ALL: [&str; 4] = ["always", "consistent", "necessary", "never"];
        let options = |o: &str| -> Vec<String> {
            if o == "*" { ALL.iter().map(|s| s.to_string()).collect() } else { vec![o.to_owned()] }
        };
        let mut expected: Vec<(u32, u32)> =
            locations.iter().map(|(needle, n)| occurrence(code, needle, *n)).map(|(s, e)| (s + 10, e + 10)).collect();
        expected.sort();
        let wrapped = format!("fun f() {{ {code} }}");
        for single in options(single_line) {
            for multi in options(multi_line) {
                let config = format!("singleLine: '{single}'\nmultiLine: '{multi}'");
                let findings = lint_with(provider(), &config, &wrapped);
                assert_eq!(text_locations(&findings), expected, "singleLine={single}, multiLine={multi}, code:\n{code}");
            }
        }
    }
}
