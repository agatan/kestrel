//! Declarative custom rules (`ktrs-rules.yml`): Kotlin code patterns with metavariables,
//! ast-grep style combinators and ruleguard style type predicates over the semantic model.
//! See docs/CUSTOM_RULES.md for the syntax.
//!
//! Rules are compiled once into matcher trees. Each rule runs only over the nodes of its
//! anchor kinds (from the kind index), so the per-file cost is proportional to the number of
//! candidate nodes, not to the file size times the number of rules. Rules without type
//! predicates also run without type resolution.

pub mod pattern;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use regex::Regex;
use yaml_rust2::{Yaml, YamlLoader};

use ktrs_semantic::{Semantic, Type};
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::config::Config;
use crate::psi::Psi;
use crate::rule::{FileContext, Rule, RuleMeta};
use pattern::{Env, Pattern};

/// File name looked up next to the detekt configuration.
pub const RULES_FILE_NAME: &str = "ktrs-rules.yml";
/// Rule set id of custom rules unless the file sets `ruleSet`.
pub const DEFAULT_RULE_SET: &str = "custom";

/// A custom rule ready to be added to an engine (`Engine::add_custom_rules`).
pub struct CustomRule {
    pub meta: RuleMeta,
    /// The rule's own settings (`active`, `severity`, `includes`, `excludes`), below the detekt
    /// configuration of the rule.
    pub defaults: Config,
    /// Instantiates the rule with its effective configuration (detekt.yml over `defaults`).
    pub create: Arc<dyn Fn(&Config) -> Arc<dyn Rule> + Send + Sync>,
}

/// Loads a rules file: pattern rules (`ktrs-rules.yml`) or a script rule (`.js`/`.ts`).
pub fn load(path: &Path) -> Result<Vec<CustomRule>, String> {
    if path.extension().is_some_and(|e| matches!(e.to_str(), Some("js" | "mjs" | "ts" | "mts"))) {
        return crate::script::load(&[path.to_path_buf()], DEFAULT_RULE_SET);
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse_in(&text, path.parent()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The files [`load`] reads for `path`: the rules file and the scripts its `scripts:` entries
/// name (the inputs of cached lint results).
pub fn input_files(path: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = vec![path.to_path_buf()];
    if path.extension().is_some_and(|e| matches!(e.to_str(), Some("js" | "mjs" | "ts" | "mts"))) {
        return Ok(out);
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let docs = YamlLoader::load_from_str(&text).map_err(|e| format!("{}: invalid YAML: {e}", path.display()))?;
    let scripts = docs.first().and_then(|d| d.as_hash()).and_then(|h| h.get(&Yaml::String("scripts".to_owned())));
    if let (Some(scripts), Some(base)) = (scripts, path.parent()) {
        let patterns = string_list(scripts, "scripts").map_err(|e| format!("{}: {e}", path.display()))?;
        out.extend(crate::script::resolve_script_paths(base, &patterns).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    Ok(out)
}

/// Parses and compiles pattern rules from YAML text (`scripts:` entries are not allowed here,
/// see [`load`]).
pub fn parse(text: &str) -> Result<Vec<CustomRule>, String> {
    parse_in(text, None)
}

/// Parses a rules file whose `scripts:` are relative to `base`.
fn parse_in(text: &str, base: Option<&Path>) -> Result<Vec<CustomRule>, String> {
    let docs = YamlLoader::load_from_str(text).map_err(|e| format!("invalid YAML: {e}"))?;
    let Some(doc) = docs.into_iter().next() else { return Ok(Vec::new()) };
    let root = doc.as_hash().ok_or("the rules file must be a mapping with `rules:`")?;
    let mut rule_set = DEFAULT_RULE_SET.to_owned();
    let mut rules_yaml = None;
    let mut scripts = Vec::new();
    for (k, v) in root {
        match k.as_str() {
            Some("ruleSet") => rule_set = v.as_str().ok_or("`ruleSet` must be a string")?.to_owned(),
            Some("rules") => rules_yaml = Some(v.as_vec().ok_or("`rules` must be a list")?),
            Some("scripts") => scripts = string_list(v, "scripts")?,
            _ => return Err(format!("unknown key `{}` (expected `ruleSet`, `rules`, `scripts`)", yaml_key(k))),
        }
    }
    let rule_set: &'static str = Box::leak(rule_set.into_boxed_str());
    let mut out = Vec::new();
    let mut ids = std::collections::HashSet::new();
    for r in rules_yaml.into_iter().flatten() {
        let rule = compile_rule(r, rule_set)?;
        if !ids.insert(rule.meta.id) {
            return Err(format!("duplicate rule id `{}`", rule.meta.id));
        }
        out.push(rule);
    }
    if !scripts.is_empty() {
        let base = base.ok_or("`scripts` need a rules file to resolve their paths against")?;
        let paths = crate::script::resolve_script_paths(base, &scripts)?;
        for rule in crate::script::load(&paths, rule_set)? {
            if !ids.insert(rule.meta.id) {
                return Err(format!("duplicate rule id `{}`", rule.meta.id));
            }
            out.push(rule);
        }
    }
    Ok(out)
}

fn yaml_key(k: &Yaml) -> String {
    match k {
        Yaml::String(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn compile_rule(y: &Yaml, rule_set: &'static str) -> Result<CustomRule, String> {
    let h = y.as_hash().ok_or("each rule must be a mapping")?;
    let get = |key: &str| h.get(&Yaml::String(key.to_owned()));
    let id = get("id").and_then(Yaml::as_str).ok_or("a rule needs an `id`")?;
    if !id.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(format!("rule id `{id}` must be alphanumeric and start with a letter"));
    }
    let err = |e: String| format!("rule `{id}`: {e}");
    for (k, _) in h {
        let key = yaml_key(k);
        if !matches!(key.as_str(), "id" | "message" | "description" | "severity" | "active" | "includes" | "excludes" | "aliases" | "match") {
            return Err(err(format!("unknown key `{key}`")));
        }
    }
    let message = get("message").and_then(Yaml::as_str).ok_or_else(|| err("a rule needs a `message`".into()))?.to_owned();
    let description = get("description").and_then(Yaml::as_str).map(str::to_owned).unwrap_or_else(|| message.clone());
    let m = get("match").ok_or_else(|| err("a rule needs `match`".into()))?;
    let matcher = compile_matcher(m).map_err(err)?;
    let mut anchors = matcher.anchors();
    if anchors.is_none() && matcher.uses_call() {
        anchors = Some(vec![CALL_EXPRESSION]);
    }
    let mut anchors = anchors.ok_or_else(|| err("cannot tell which nodes to visit: add `kind`, `pattern` or `call` to `match`".into()))?;
    anchors.sort();
    anchors.dedup();
    let requires_types = matcher.requires_types();
    // The rule's own settings, as a detekt config fragment.
    let mut defaults = yaml_rust2::yaml::Hash::new();
    for key in ["active", "severity", "includes", "excludes", "aliases"] {
        if let Some(v) = get(key) {
            defaults.insert(Yaml::String(key.to_owned()), v.clone());
        }
    }
    let defaults = crate::default_config::config_from_yaml(&Yaml::Hash(defaults));
    let id: &'static str = Box::leak(id.to_owned().into_boxed_str());
    let meta = RuleMeta {
        id,
        rule_set,
        description: Box::leak(description.into_boxed_str()),
        active_by_default: true,
        requires_types,
        autocorrect: false,
    };
    let rule = PatternRule { meta: meta.clone(), matcher, anchors, message: Message::parse(&message) };
    let rule: Arc<dyn Rule> = Arc::new(rule);
    Ok(CustomRule { meta, defaults, create: Arc::new(move |_| rule.clone()) })
}

// ----------------------------------------------------------------------------- matchers

/// Compiled node predicate.
enum Matcher {
    Kind(SyntaxKind),
    Pattern(Box<Pattern>),
    /// The node's text matches (unanchored search).
    Regex(Regex),
    /// The declaration's name matches (unanchored search).
    Name(Regex),
    Modifier(String),
    Call(Box<CallMatcher>),
    /// Expression type.
    Type(TypeMatcher),
    /// The declared symbol or the resolved callee/reference has an annotation (FQ name).
    AnnotatedWith(String),
    All(Vec<Matcher>),
    Any(Vec<Matcher>),
    Not(Box<Matcher>),
    /// Some strict ancestor matches.
    Inside(Box<Matcher>),
    /// Some strict descendant matches.
    Has(Box<Matcher>),
    /// Constraints on metavariables bound by the matchers before it.
    Where(Vec<(String, Matcher)>),
}

struct CallMatcher {
    callee: Vec<Regex>,
    receiver_type: Option<TypeMatcher>,
    return_type: Option<TypeMatcher>,
    argument_count: Option<usize>,
    missing_argument: Vec<String>,
    /// By parameter name or index.
    arguments: Vec<(ArgumentKey, Matcher)>,
    callee_annotated_with: Option<String>,
}

enum ArgumentKey {
    Index(u32),
    Name(String),
}

#[derive(Default)]
struct TypeMatcher {
    is: Vec<String>,
    subtype_of: Vec<String>,
    not_subtype_of: Vec<String>,
    nullable: Option<bool>,
    platform: Option<bool>,
}

fn string_list(y: &Yaml, what: &str) -> Result<Vec<String>, String> {
    match y {
        Yaml::String(s) => Ok(vec![s.clone()]),
        Yaml::Array(a) => a.iter().map(|x| x.as_str().map(str::to_owned).ok_or_else(|| format!("`{what}` must be a string or a list of strings"))).collect(),
        _ => Err(format!("`{what}` must be a string or a list of strings")),
    }
}

/// `java.time.*.now`: `*` matches any characters.
fn glob(s: &str) -> Result<Regex, String> {
    let re = format!("^{}$", regex::escape(s).replace("\\*", ".*"));
    Regex::new(&re).map_err(|e| e.to_string())
}

fn as_bool(y: &Yaml, what: &str) -> Result<bool, String> {
    y.as_bool().ok_or_else(|| format!("`{what}` must be true or false"))
}

fn compile_type(y: &Yaml) -> Result<TypeMatcher, String> {
    let mut m = TypeMatcher::default();
    match y {
        Yaml::String(_) | Yaml::Array(_) => m.subtype_of = string_list(y, "type")?,
        Yaml::Hash(h) => {
            for (k, v) in h {
                match yaml_key(k).as_str() {
                    "is" => m.is = string_list(v, "is")?,
                    "subtypeOf" => m.subtype_of = string_list(v, "subtypeOf")?,
                    "notSubtypeOf" => m.not_subtype_of = string_list(v, "notSubtypeOf")?,
                    "nullable" => m.nullable = Some(as_bool(v, "nullable")?),
                    "platform" => m.platform = Some(as_bool(v, "platform")?),
                    other => return Err(format!("unknown type predicate `{other}` (expected is, subtypeOf, notSubtypeOf, nullable, platform)")),
                }
            }
        }
        _ => return Err("a type predicate must be a FQ class name, a list of them, or a mapping".into()),
    }
    Ok(m)
}

fn compile_call(y: &Yaml) -> Result<CallMatcher, String> {
    let h = y.as_hash().ok_or("`call` must be a mapping")?;
    let mut c = CallMatcher { callee: Vec::new(), receiver_type: None, return_type: None, argument_count: None, missing_argument: Vec::new(), arguments: Vec::new(), callee_annotated_with: None };
    for (k, v) in h {
        match yaml_key(k).as_str() {
            "callee" => c.callee = string_list(v, "callee")?.iter().map(|s| glob(s)).collect::<Result<_, _>>()?,
            "receiverType" => c.receiver_type = Some(compile_type(v)?),
            "returnType" => c.return_type = Some(compile_type(v)?),
            "argumentCount" => c.argument_count = Some(v.as_i64().filter(|n| *n >= 0).ok_or("`argumentCount` must be a non-negative integer")? as usize),
            "missingArgument" => c.missing_argument = string_list(v, "missingArgument")?,
            "annotatedWith" => c.callee_annotated_with = Some(v.as_str().ok_or("`annotatedWith` must be a FQ annotation name")?.to_owned()),
            "arguments" => {
                let args = v.as_hash().ok_or("`arguments` must map parameter names or indices to matchers")?;
                for (ak, av) in args {
                    let key = match ak {
                        Yaml::Integer(i) if *i >= 0 => ArgumentKey::Index(*i as u32),
                        Yaml::String(s) => match s.parse::<u32>() {
                            Ok(i) => ArgumentKey::Index(i),
                            Err(_) => ArgumentKey::Name(s.clone()),
                        },
                        _ => return Err("`arguments` keys must be parameter names or indices".into()),
                    };
                    c.arguments.push((key, compile_matcher(av)?));
                }
            }
            other => return Err(format!("unknown call predicate `{other}` (expected callee, receiverType, returnType, argumentCount, missingArgument, arguments, annotatedWith)")),
        }
    }
    Ok(c)
}

fn compile_list(y: &Yaml, what: &str) -> Result<Vec<Matcher>, String> {
    y.as_vec().ok_or_else(|| format!("`{what}` must be a list of matchers"))?.iter().map(compile_matcher).collect()
}

/// A matcher mapping; its keys are combined with AND (`where` last).
fn compile_matcher(y: &Yaml) -> Result<Matcher, String> {
    let h = y.as_hash().ok_or("a matcher must be a mapping")?;
    let mut parts = Vec::new();
    let mut where_ = None;
    for (k, v) in h {
        let m = match yaml_key(k).as_str() {
            "kind" => {
                let name = v.as_str().ok_or("`kind` must be a node kind name")?;
                Matcher::Kind(SyntaxKind::node_from_name(name).ok_or_else(|| format!("unknown node kind `{name}`"))?)
            }
            "pattern" => Matcher::Pattern(Box::new(Pattern::parse(v.as_str().ok_or("`pattern` must be a string")?)?)),
            "regex" => Matcher::Regex(Regex::new(v.as_str().ok_or("`regex` must be a string")?).map_err(|e| e.to_string())?),
            "name" => Matcher::Name(Regex::new(v.as_str().ok_or("`name` must be a string")?).map_err(|e| e.to_string())?),
            "modifier" => Matcher::Modifier(v.as_str().ok_or("`modifier` must be a keyword")?.to_owned()),
            "call" => Matcher::Call(Box::new(compile_call(v)?)),
            "type" => Matcher::Type(compile_type(v)?),
            "annotatedWith" => Matcher::AnnotatedWith(v.as_str().ok_or("`annotatedWith` must be a FQ annotation name")?.to_owned()),
            "all" => Matcher::All(compile_list(v, "all")?),
            "any" => Matcher::Any(compile_list(v, "any")?),
            "not" => Matcher::Not(Box::new(compile_matcher(v)?)),
            "inside" => Matcher::Inside(Box::new(compile_matcher(v)?)),
            "has" => Matcher::Has(Box::new(compile_matcher(v)?)),
            "where" => {
                let w = v.as_hash().ok_or("`where` must map metavariables to matchers")?;
                let mut c = Vec::new();
                for (mk, mv) in w {
                    let name = yaml_key(mk);
                    let name = name.strip_prefix('$').ok_or_else(|| format!("`where` keys are metavariables like `$X`, got `{name}`"))?.to_owned();
                    c.push((name, compile_matcher(mv)?));
                }
                where_ = Some(Matcher::Where(c));
                continue;
            }
            other => return Err(format!("unknown matcher `{other}` (expected kind, pattern, regex, name, modifier, call, type, annotatedWith, all, any, not, inside, has, where)")),
        };
        parts.push(m);
    }
    parts.extend(where_);
    match parts.len() {
        0 => Err("empty matcher".into()),
        1 => Ok(parts.pop().expect("one")),
        _ => Ok(Matcher::All(parts)),
    }
}

impl Matcher {
    /// Node kinds this matcher can match (`None`: unconstrained).
    fn anchors(&self) -> Option<Vec<SyntaxKind>> {
        match self {
            Matcher::Kind(k) => Some(vec![*k]),
            Matcher::Pattern(p) => p.root_kind().map(|k| vec![k]),
            Matcher::All(ms) => {
                let mut acc: Option<Vec<SyntaxKind>> = None;
                for a in ms.iter().filter_map(Matcher::anchors) {
                    acc = Some(match acc {
                        None => a,
                        Some(prev) => prev.into_iter().filter(|k| a.contains(k)).collect(),
                    });
                }
                acc
            }
            Matcher::Any(ms) => {
                let mut acc = Vec::new();
                for m in ms {
                    acc.extend(m.anchors()?);
                }
                Some(acc)
            }
            _ => None,
        }
    }

    fn uses_call(&self) -> bool {
        match self {
            Matcher::Call(_) => true,
            Matcher::All(ms) | Matcher::Any(ms) => ms.iter().any(Matcher::uses_call),
            _ => false,
        }
    }

    fn requires_types(&self) -> bool {
        match self {
            Matcher::Call(_) | Matcher::Type(_) | Matcher::AnnotatedWith(_) => true,
            Matcher::All(ms) | Matcher::Any(ms) => ms.iter().any(Matcher::requires_types),
            Matcher::Not(m) | Matcher::Inside(m) | Matcher::Has(m) => m.requires_types(),
            Matcher::Where(c) => c.iter().any(|(_, m)| m.requires_types()),
            Matcher::Kind(_) | Matcher::Pattern(_) | Matcher::Regex(_) | Matcher::Name(_) | Matcher::Modifier(_) => false,
        }
    }

    fn matches(&self, cx: &Cx<'_>, n: NodeId, env: &mut Env) -> bool {
        let t = cx.tree;
        match self {
            Matcher::Kind(k) => t.kind(n) == *k,
            Matcher::Pattern(p) => p.matches(t, n, env),
            Matcher::Regex(r) => r.is_match(t.node_text(n)),
            Matcher::Name(r) => t.name(n).is_some_and(|name| r.is_match(name)),
            Matcher::Modifier(m) => t.modifier_list(n).is_some_and(|ml| t.children(ml).any(|c| t.kind(c).is_token() && t.node_text(c) == m)),
            Matcher::Call(c) => cx.sem.is_some_and(|sem| c.matches(cx, sem, n, env)),
            Matcher::Type(ty) => cx.sem.and_then(|sem| sem.expression_type(n)).is_some_and(|x| ty.matches(x)),
            Matcher::AnnotatedWith(a) => cx.sem.is_some_and(|sem| {
                let symbol = sem.declaration(n).or_else(|| sem.call(n).map(|c| c.symbol())).or_else(|| sem.reference(n));
                symbol.is_some_and(|s| s.has_annotation(a))
            }),
            Matcher::All(ms) => ms.iter().all(|m| m.matches(cx, n, env)),
            Matcher::Any(ms) => ms.iter().any(|m| {
                let saved = env.clone();
                let ok = m.matches(cx, n, env);
                if !ok {
                    *env = saved;
                }
                ok
            }),
            Matcher::Not(m) => !m.matches(cx, n, &mut env.clone()),
            Matcher::Inside(m) => {
                let mut p = t.parent(n);
                while let Some(x) = p {
                    if m.matches(cx, x, &mut env.clone()) {
                        return true;
                    }
                    p = t.parent(x);
                }
                false
            }
            Matcher::Has(m) => t.descendants(n).any(|d| d != n && !t.kind(d).is_token() && m.matches(cx, d, &mut env.clone())),
            Matcher::Where(constraints) => constraints.iter().all(|(name, m)| match env.get(name) {
                Some(x) => m.matches(cx, x, &mut env.clone()),
                None => match env.get_multi(name) {
                    Some(xs) => xs.to_vec().into_iter().all(|x| m.matches(cx, x, &mut env.clone())),
                    None => false,
                },
            }),
        }
    }
}

impl TypeMatcher {
    fn matches(&self, ty: Type<'_>) -> bool {
        (self.is.is_empty() || self.is.iter().any(|c| ty.is_class(c)))
            && (self.subtype_of.is_empty() || self.subtype_of.iter().any(|c| ty.is_subtype_of(c)))
            && !self.not_subtype_of.iter().any(|c| ty.is_subtype_of(c))
            && self.nullable.is_none_or(|n| ty.can_be_null() == n)
            && self.platform.is_none_or(|p| ty.is_flexible() == p)
    }
}

/// The call expression with the syntactic arguments of a call-like node.
fn call_expression(t: &SyntaxTree, n: NodeId) -> Option<NodeId> {
    match t.kind(n) {
        CALL_EXPRESSION => Some(n),
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => t.selector_expression(n).filter(|s| t.kind(*s) == CALL_EXPRESSION),
        _ => None,
    }
}

impl CallMatcher {
    fn matches(&self, cx: &Cx<'_>, sem: Semantic<'_>, n: NodeId, env: &mut Env) -> bool {
        let Some(call) = sem.call(n) else { return false };
        let symbol = call.symbol();
        if !self.callee.is_empty() {
            let fq = symbol.info().fq_name;
            if !self.callee.iter().any(|g| g.is_match(&fq)) {
                return false;
            }
        }
        if let Some(r) = &self.receiver_type {
            let receiver = call.extension_receiver().or_else(|| call.dispatch_receiver());
            if !receiver.is_some_and(|ty| r.matches(ty)) {
                return false;
            }
        }
        if let Some(r) = &self.return_type {
            if !call.return_type().is_some_and(|ty| r.matches(ty)) {
                return false;
            }
        }
        if let Some(count) = self.argument_count {
            let actual = call_expression(cx.tree, n).map(|c| cx.tree.value_arguments(c).len()).unwrap_or(0);
            if actual != count {
                return false;
            }
        }
        if let Some(a) = &self.callee_annotated_with {
            if !symbol.has_annotation(a) {
                return false;
            }
        }
        if !self.missing_argument.is_empty() || !self.arguments.is_empty() {
            let params = symbol.value_parameters();
            let index_of = |name: &str| params.iter().position(|p| p.name == name).map(|i| i as u32);
            for name in &self.missing_argument {
                // A parameter the callee does not have is not "missing".
                let Some(i) = index_of(name) else { return false };
                if call.arguments_of(i).next().is_some() {
                    return false;
                }
            }
            for (key, m) in &self.arguments {
                let index = match key {
                    ArgumentKey::Index(i) => Some(*i),
                    ArgumentKey::Name(name) => index_of(name),
                };
                let Some(index) = index else { return false };
                let nodes: Vec<NodeId> = call.arguments_of(index).collect();
                if nodes.is_empty() || !nodes.into_iter().all(|a| m.matches(cx, a, env)) {
                    return false;
                }
            }
        }
        true
    }
}

// ----------------------------------------------------------------------------- rule

struct Cx<'a> {
    tree: &'a SyntaxTree,
    sem: Option<Semantic<'a>>,
}

/// A message with `$NAME` metavariable references.
enum Segment {
    Text(String),
    Var(String),
}

struct Message(Vec<Segment>);

impl Message {
    fn parse(s: &str) -> Message {
        let mut out = Vec::new();
        let mut rest = s;
        while let Some(i) = rest.find('$') {
            let name_len = rest[i + 1..].bytes().take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_').count();
            if name_len == 0 {
                out.push(Segment::Text(rest[..=i].to_owned()));
                rest = &rest[i + 1..];
                continue;
            }
            out.push(Segment::Text(rest[..i].to_owned()));
            out.push(Segment::Var(rest[i + 1..i + 1 + name_len].to_owned()));
            rest = &rest[i + 1 + name_len..];
        }
        out.push(Segment::Text(rest.to_owned()));
        Message(out)
    }

    fn render(&self, t: &SyntaxTree, env: &Env) -> String {
        let mut s = String::new();
        for seg in &self.0 {
            match seg {
                Segment::Text(x) => s.push_str(x),
                Segment::Var(v) => match (env.get(v), env.get_multi(v)) {
                    (Some(n), _) => s.push_str(t.node_text(n)),
                    (None, Some(ns)) => s.push_str(&ns.iter().map(|n| t.node_text(*n)).collect::<Vec<_>>().join(", ")),
                    (None, None) => {
                        s.push('$');
                        s.push_str(v);
                    }
                },
            }
        }
        s
    }
}

struct PatternRule {
    meta: RuleMeta,
    matcher: Matcher,
    anchors: Vec<SyntaxKind>,
    message: Message,
}

impl Rule for PatternRule {
    fn meta(&self) -> &RuleMeta {
        &self.meta
    }

    fn check(&self, ctx: &mut FileContext<'_>) {
        let cx = Cx { tree: ctx.tree, sem: ctx.semantic() };
        let mut env = Env::default();
        let mut found = Vec::new();
        for &k in &self.anchors {
            for &n in ctx.nodes(k) {
                env.clear();
                if self.matcher.matches(&cx, n, &mut env) {
                    found.push((n, self.message.render(cx.tree, &env)));
                }
            }
        }
        for (n, m) in found {
            ctx.report(n, m);
        }
    }
}

#[cfg(test)]
mod tests;
