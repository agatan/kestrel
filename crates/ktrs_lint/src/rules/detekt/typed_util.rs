//! Helpers shared by the ports of detekt rules that require type resolution
//! (detekt-psi-utils' Analysis API extensions, Copyright detekt contributors, Apache License 2.0;
//! modified: translated to Rust).

use ktrs_semantic::Semantic;
use ktrs_syntax::kind::SyntaxKind::*;
use ktrs_syntax::{NodeId, SyntaxTree};

use crate::psi::Psi;

/// Defines `provider()` and a unit rule struct whose `check` is `$check(ctx, sem, meta)`, for
/// rules without configuration.
#[macro_export]
macro_rules! simple_typed_rule {
    ($ty:ident, $id:literal, $set:literal, $desc:expr, $active:expr, $check:expr) => {
        pub fn provider() -> $crate::rule::RuleProvider {
            $crate::rule::RuleProvider {
                meta: $crate::rule::RuleMeta { id: $id, rule_set: $set, description: $desc, active_by_default: $active, requires_types: true, autocorrect: false },
                create: |meta, _config| Box::new($ty { meta: meta.clone() }),
            }
        }

        struct $ty {
            meta: $crate::rule::RuleMeta,
        }

        impl $crate::rule::Rule for $ty {
            fn meta(&self) -> &$crate::rule::RuleMeta {
                &self.meta
            }
            fn check(&self, ctx: &mut $crate::rule::FileContext<'_>) {
                let Some(sem) = ctx.semantic() else { return };
                let f: fn(&mut $crate::rule::FileContext<'_>, ktrs_semantic::Semantic<'_>, &$crate::rule::RuleMeta) = $check;
                f(ctx, sem, &self.meta);
            }
        }
    };
}

/// `KtCallExpression.isCalling(callableIds)`: the call resolves to a function with one of the
/// given FQ names (`resolveToCall()?.singleFunctionCallOrNull()?.symbol?.callableId`).
pub fn is_calling(sem: Semantic<'_>, call: NodeId, fq_names: &[&str]) -> bool {
    sem.call(call).is_some_and(|c| c.kind() == ktrs_semantic::CallKind::Function && fq_names.contains(&c.fq_name().as_str()))
}

/// `KtValueArgument.isString()`: a string template or an expression of type `String`.
pub fn is_string_argument(t: &SyntaxTree, sem: Semantic<'_>, arg: NodeId) -> bool {
    let Some(e) = t.argument_expression(arg) else { return false };
    t.kind(e) == STRING_TEMPLATE || sem.expression_type(e).is_some_and(|ty| ty.is_string())
}

/// `isEmptyOrSingleStringArgument()`.
pub fn is_empty_or_single_string_argument(t: &SyntaxTree, sem: Semantic<'_>, args: &[NodeId]) -> bool {
    args.is_empty() || (args.len() == 1 && is_string_argument(t, sem, args[0]))
}

/// `KtThrowExpression.isExceptionOfType<T>()`: the first call below the throw names `simple_name`.
pub fn is_exception_of_type(t: &SyntaxTree, throw: NodeId, simple_name: &str) -> bool {
    first_call(t, throw).and_then(|c| t.children(c).next()).is_some_and(|f| t.node_text(f) == simple_name)
}

/// `findDescendantOfType<KtCallExpression>()`.
pub fn first_call(t: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    t.descendants(node).find(|d| *d != node && t.kind(*d) == CALL_EXPRESSION)
}

/// `KtThrowExpression.arguments`.
pub fn throw_arguments(t: &SyntaxTree, throw: NodeId) -> Vec<NodeId> {
    first_call(t, throw).map(|c| t.value_arguments(c)).unwrap_or_default()
}

/// `KtThrowExpression.isEnclosedByConditionalStatement()`.
pub fn is_enclosed_by_conditional_statement(t: &SyntaxTree, throw: NodeId) -> bool {
    let is_container = |n: Option<NodeId>| n.is_some_and(|n| matches!(t.kind(n), THEN | ELSE | BODY));
    let parent = t.parent(throw);
    match parent.map(|p| t.kind(p)) {
        Some(THEN | ELSE | BODY) => true,
        Some(BLOCK) => is_container(parent.and_then(|p| t.parent(p))),
        _ => false,
    }
}

/// `KtBinaryExpression.isNonNullCheck()`.
pub fn is_non_null_check(t: &SyntaxTree, binary: NodeId) -> bool {
    t.kind(binary) == BINARY_EXPRESSION
        && t.operation_token(binary) == Some(EXCLEQ)
        && (t.binary_left(binary).is_some_and(|l| t.node_text(l) == "null") || t.binary_right(binary).is_some_and(|r| t.node_text(r) == "null"))
}

/// detekt-psi-utils `FunctionMatcher` (symbol matching): `a.b.f` matches by name,
/// `a.b.f(kotlin.String, vararg kotlin.Int)` by name and parameter types (receiver first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionMatcher {
    pub fully_qualified_name: String,
    pub parameters: Option<Vec<String>>,
}

impl FunctionMatcher {
    /// `FunctionMatcher.fromFunctionSignature`; `None` when the signature is malformed.
    pub fn from_signature(signature: &str) -> Option<FunctionMatcher> {
        // `((?:[^()`]|`.*`)*)(?:\((.*)\))?`
        let (name, params) = match signature.find('(').filter(|_| !signature.starts_with('`') || signature.matches('`').count() % 2 == 0) {
            Some(i) if signature.ends_with(')') => (&signature[..i], Some(&signature[i + 1..signature.len() - 1])),
            Some(_) => return None,
            None => (signature, None),
        };
        let parameters = match params {
            Some(p) => Some(split_params(p)?.into_iter().map(|x| change_if_lambda(&x).unwrap_or(x)).collect()),
            None => None,
        };
        Some(FunctionMatcher { fully_qualified_name: name.replace('`', ""), parameters })
    }

    /// `match(function: KtNamedFunction, fullAnalysis)`: by the function's name or declared
    /// fully qualified name; with parameters only under full analysis, by the declared types.
    pub fn matches_declaration(&self, t: &SyntaxTree, sem: Option<Semantic<'_>>, function: NodeId) -> bool {
        if self.parameters.is_some() && sem.is_none() {
            return false;
        }
        let named = t.name(function) == Some(self.fully_qualified_name.as_str()) || declared_fq_name(t, function).as_deref() == Some(self.fully_qualified_name.as_str());
        if !named {
            return false;
        }
        let Some(expected) = &self.parameters else { return true };
        let Some(symbol) = sem.and_then(|s| s.declaration(function)) else { return false };
        Self::encountered_parameters(sem.expect("checked above"), symbol) == *expected
    }

    /// `match(symbol: KaCallableSymbol)`.
    pub fn matches(&self, sem: Semantic<'_>, symbol: ktrs_semantic::Symbol<'_>) -> bool {
        self.matches_named(sem, symbol, &callable_fq_name_string(sem, symbol))
    }

    /// [`Self::matches`] given `symbol`'s `callable_fq_name_string` (computed once for many
    /// matchers).
    pub fn matches_named(&self, sem: Semantic<'_>, symbol: ktrs_semantic::Symbol<'_>, fq_name: &str) -> bool {
        if fq_name != self.fully_qualified_name {
            return false;
        }
        let Some(expected) = &self.parameters else { return true };
        Self::encountered_parameters(sem, symbol) == *expected
    }

    /// The receiver and value parameter types of `symbol` as detekt renders them.
    fn encountered_parameters(sem: Semantic<'_>, symbol: ktrs_semantic::Symbol<'_>) -> Vec<String> {
        let mut encountered: Vec<String> = Vec::new();
        encountered.extend(symbol.receiver_type().map(type_fq_name_string));
        for p in symbol.value_parameters() {
            match p.vararg_element {
                Some(e) => encountered.push(format!("vararg {}", type_fq_name_string(sem.ty(e)))),
                None => encountered.push(type_fq_name_string(sem.ty(p.ty))),
            }
        }
        encountered
    }
}

/// `KaType.asFqNameString()`.
pub fn type_fq_name_string(ty: ktrs_semantic::Type<'_>) -> String {
    match ty.class_symbol() {
        Some(c) => c.fq_name(),
        None => ty.render().replace('/', ".").trim_end_matches('!').to_owned(),
    }
}

/// `KaCallableSymbol.asFqNameString()`.
pub fn callable_fq_name_string(sem: Semantic<'_>, symbol: ktrs_semantic::Symbol<'_>) -> String {
    let info = symbol.info();
    if info.kind == ktrs_semantic::SymbolKind::Constructor {
        return format!("{}.<init>", info.containing_class.unwrap_or_default());
    }
    if info.is_local {
        return symbol.return_type().map(type_fq_name_string).unwrap_or(info.fq_name);
    }
    let _ = sem;
    info.fq_name
}

/// `KtNamedDeclaration.fqName`: the package and containing classes of a top-level or member
/// declaration; `None` for local declarations.
fn declared_fq_name(t: &SyntaxTree, declaration: NodeId) -> Option<String> {
    let name = match t.name(declaration) {
        Some(n) => n.to_owned(),
        None if t.kind(declaration) == OBJECT_DECLARATION => "Companion".to_owned(),
        None => return None,
    };
    let parent = t.parent(declaration)?;
    match t.kind(parent) {
        KT_FILE => Some(t.package_name()).map(|p| if p.is_empty() { name.clone() } else { format!("{p}.{name}") }),
        CLASS_BODY => {
            let owner = t.parent(parent).filter(|o| matches!(t.kind(*o), CLASS | OBJECT_DECLARATION))?;
            Some(format!("{}.{name}", declared_fq_name(t, owner)?))
        }
        _ => None,
    }
}

fn split_params(s: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut level = 0i32;
    let mut cur = String::new();
    for c in s.chars() {
        if c == ',' && level == 0 {
            out.push(cur.trim().to_owned());
            cur.clear();
        } else {
            if c == '(' {
                level += 1;
            }
            if c == ')' {
                level -= 1;
            }
            if level < 0 {
                return None;
            }
            cur.push(c);
        }
    }
    let last = cur.trim();
    if !last.is_empty() {
        out.push(last.to_owned());
    }
    Some(out)
}

/// `changeIfLambda`: `(A, B) -> C` is `kotlin.Function2`.
fn change_if_lambda(param: &str) -> Option<String> {
    let rest = param.strip_prefix('(')?;
    let mut level = 0i32;
    let mut end = None;
    for (i, c) in rest.char_indices() {
        if c == '(' {
            level += 1;
        }
        if c == ')' {
            if level == 0 {
                end = Some(i);
                break;
            }
            level -= 1;
        }
    }
    let end = end?;
    let params = split_params(&rest[..end])?;
    Some(format!("kotlin.Function{}", params.len()))
}

/// The Analysis API's `KtExpression.isUsedAsExpression` over the PSI-shaped tree: whether the
/// value of `e` is used by its parent. The upstream implementation
/// (`KaFirExpressionInformationProvider`) is not part of the local Kotlin checkout, so this
/// follows its documented contract — values are used unless they are non-final block
/// statements, block bodies' results, loop bodies, `finally` blocks or assignment targets, and a
/// branch/selector is used iff its enclosing expression is; lambda results are used unless the
/// lambda returns `Unit` — and is validated by the ported detekt tests of the rules using it.
pub fn is_used_as_expression(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId) -> bool {
    let Some(p) = t.parent(e) else { return false };
    match t.kind(p) {
        PARENTHESIZED | LABELED_EXPRESSION | ANNOTATED_EXPRESSION => is_used_as_expression(t, sem, p),
        BLOCK => {
            if t.block_statements(p).last() != Some(&e) {
                return false;
            }
            let Some(owner) = t.parent(p) else { return false };
            match t.kind(owner) {
                FUNCTION_LITERAL => sem.declaration(owner).and_then(|s| s.return_type()).is_some_and(|r| !r.is_unit()),
                THEN | ELSE => t.parent(owner).is_some_and(|i| is_used_as_expression(t, sem, i)),
                WHEN_ENTRY => t.parent(owner).is_some_and(|w| is_used_as_expression(t, sem, w)),
                TRY | CATCH => {
                    let try_expr = if t.kind(owner) == TRY { owner } else { t.parent(owner).unwrap_or(owner) };
                    is_used_as_expression(t, sem, try_expr)
                }
                // Block bodies of declarations, loop bodies, `finally`, script/file level blocks.
                _ => false,
            }
        }
        THEN | ELSE => t.parent(p).is_some_and(|i| is_used_as_expression(t, sem, i)),
        BODY => false,
        WHEN_ENTRY => {
            // Conditions are `WHEN_CONDITION_*` nodes; the direct expression child is the result.
            t.parent(p).is_some_and(|w| is_used_as_expression(t, sem, w))
        }
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => {
            if t.receiver_expression(p) == Some(e) {
                true
            } else {
                is_used_as_expression(t, sem, p)
            }
        }
        BINARY_EXPRESSION => {
            let op = t.operation_token(p);
            let is_assignment = matches!(op, Some(EQ | PLUSEQ | MINUSEQ | MULTEQ | DIVEQ | PERCEQ));
            if is_assignment {
                t.binary_right(p) == Some(e)
            } else if op == Some(ELVIS) && t.binary_right(p) == Some(e) {
                is_used_as_expression(t, sem, p)
            } else {
                true
            }
        }
        FINALLY | CLASS_BODY | KT_FILE | CLASS_INITIALIZER | SCRIPT => false,
        _ => true,
    }
}

/// detekt-psi-utils `AnnotationExcluder` with full analysis: whether an annotation entry's
/// fully qualified name (or a suffix of it, e.g. `Component.Factory`) matches one of the
/// excludes. The annotation's class comes from the annotated declaration's resolved
/// annotations; unresolved annotations fall back to detekt's `FullQualifiedNameGuesser` over
/// the imports (without its table of default-imported classes).
pub struct AnnotationExcluder<'a> {
    /// `excludes.any { it.matches(name) }` (the whole name matches).
    excluded: Box<dyn Fn(&str) -> bool + 'a>,
    package: Option<String>,
    imports: Vec<(String, String)>,
    star_imports: Vec<String>,
}

impl<'a> AnnotationExcluder<'a> {
    pub fn new(t: &SyntaxTree, excludes: &'a [regex::Regex]) -> AnnotationExcluder<'a> {
        AnnotationExcluder::with_matcher(t, move |n| excludes.iter().any(|x| x.find(n).is_some_and(|m| m.start() == 0 && m.end() == n.len())))
    }

    /// An excluder over any name predicate (the rule-level `ignoreAnnotated` uses detekt's
    /// `fullyQualifiedNameGlobToRegex`, which needs a look-ahead).
    pub fn with_matcher(t: &SyntaxTree, excluded: impl Fn(&str) -> bool + 'a) -> AnnotationExcluder<'a> {
        let package = Some(t.package_name()).filter(|p| !p.is_empty());
        let mut imports = Vec::new();
        let mut star_imports = Vec::new();
        for d in t.descendants(NodeId::ROOT).filter(|n| t.kind(*n) == IMPORT_DIRECTIVE) {
            let Some(path) = t.children(d).find(|c| matches!(t.kind(*c), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION)) else { continue };
            let fq: String = t.node_text(path).split('.').map(|s| s.trim().trim_matches('`')).collect::<Vec<_>>().join(".");
            if t.children(d).any(|c| t.kind(c) == MUL) {
                star_imports.push(fq);
                continue;
            }
            let alias = t.first_child_of_kind(d, IMPORT_ALIAS).and_then(|a| t.first_child_of_kind(a, IDENTIFIER)).map(|i| t.node_text(i).trim_matches('`').to_owned());
            let name = alias.unwrap_or_else(|| fq.rsplit('.').next().unwrap_or("").to_owned());
            imports.push((name, fq));
        }
        AnnotationExcluder { excluded: Box::new(excluded), package, imports, star_imports }
    }

    /// `shouldExclude(annotationEntries)` of `owner`'s annotations.
    pub fn should_exclude(&self, t: &SyntaxTree, sem: Option<Semantic<'_>>, owner: NodeId) -> bool {
        let entries = t.annotation_entries(owner);
        if entries.is_empty() {
            return false;
        }
        let resolved: Vec<String> = sem.and_then(|s| s.declaration(owner)).map(|s| s.annotations().into_iter().map(|a| a.fq_name).collect()).unwrap_or_default();
        entries.into_iter().any(|e| {
            let Some(r) = t.annotation_type_reference(e) else { return false };
            let text = t.node_text(r);
            let short = text.rsplit('.').next().unwrap_or(text);
            let candidates: Vec<&String> = resolved.iter().filter(|f| f.rsplit('.').next() == Some(short)).collect();
            let names = match candidates[..] {
                [fq] => suffixes_of_resolved(sem, fq),
                _ => self.guessed_names(text),
            };
            names.iter().any(|n| (self.excluded)(n))
        })
    }

    fn guessed_names(&self, name: &str) -> Vec<String> {
        let first = name.split('.').next().unwrap_or(name);
        let full: Vec<String> = match self.imports.iter().find(|(a, _)| a == first) {
            Some((_, fq)) => vec![if name == first { fq.clone() } else { format!("{fq}.{}", &name[first.len() + 1..]) }],
            None => {
                let mut v = Vec::new();
                if let Some(p) = &self.package {
                    v.push(format!("{p}.{name}"));
                }
                if name.chars().next().is_some_and(char::is_lowercase) {
                    v.push(name.to_owned());
                }
                v.extend(self.star_imports.iter().map(|s| format!("{s}.{name}")));
                v
            }
        };
        let mut out = Vec::new();
        for fq in full {
            let package: Vec<&str> = fq.split('.').take_while(|s| s.chars().next().is_some_and(char::is_lowercase)).collect();
            let package = package.join(".");
            let rest = fq.strip_prefix(&format!("{package}.")).unwrap_or("");
            let parts: Vec<&str> = rest.split('.').filter(|s| !s.is_empty()).collect();
            for i in (0..parts.len()).rev() {
                out.push(parts[i..].join("."));
            }
            out.push(fq);
        }
        out
    }
}

/// The FQ name and the class-name suffixes of a resolved annotation (`a.b.C.D`: `D`, `C.D`,
/// `a.b.C.D`).
fn suffixes_of_resolved(sem: Option<Semantic<'_>>, fq: &str) -> Vec<String> {
    // The class part of the FQ name: from the class symbol's id (`a/b/C.D`).
    let relative = sem.and_then(|s| s.class_type(fq)).and_then(|t| t.class_symbol()).map(|c| c.info().id).and_then(|id| id.rsplit_once('/').map(|(_, r)| r.to_owned()).or(Some(id)));
    let relative = relative.unwrap_or_else(|| fq.rsplit('.').next().unwrap_or(fq).to_owned());
    let parts: Vec<&str> = relative.split('.').collect();
    let mut out = vec![fq.to_owned()];
    for i in (0..parts.len()).rev() {
        out.push(parts[i..].join("."));
    }
    out
}

/// Whether the label of `return@l` / `break@l` names `lambda` (`mainReference.resolveToSymbol()
/// == lambda symbol`): Kotlin resolves labels syntactically to the lambda labeled `l@{ ... }`,
/// or, without an explicit label, to the lambda passed to a call named `l`.
pub fn label_targets_lambda(t: &SyntaxTree, jump: NodeId, lambda: NodeId) -> bool {
    let Some(label) = t.target_label(jump) else { return false };
    let own = t
        .parent(lambda)
        .filter(|p| t.kind(*p) == LABELED_EXPRESSION)
        .and_then(|l| t.children(l).find(|c| t.kind(*c) == LABEL_QUALIFIER))
        .map(|q| t.node_text(q).trim_end_matches('@').trim_matches('`').to_owned());
    if let Some(own) = own {
        return own == label;
    }
    let call_name = t
        .parent(lambda)
        .filter(|p| matches!(t.kind(*p), VALUE_ARGUMENT | LAMBDA_ARGUMENT))
        .and_then(|a| t.strict_parent_of_kinds(a, &[CALL_EXPRESSION]))
        .and_then(|c| t.callee_expression(c))
        .map(|c| t.node_text(c).trim_matches('`').to_owned());
    call_name.as_deref() == Some(label)
}

/// detekt-psi-utils `KtExpression.isNullable(shouldConsiderPlatformTypeAsNullable)`.
pub fn is_nullable_expression(t: &SyntaxTree, sem: Semantic<'_>, e: NodeId, platform_is_nullable: bool) -> bool {
    if t.kind(e) == SAFE_ACCESS_EXPRESSION {
        return !sem.diagnostics_on(e).any(|d| d.factory == "UNNECESSARY_SAFE_CALL");
    }
    match sem.expression_type(e) {
        Some(ty) if ty.is_flexible() && !platform_is_nullable => false,
        Some(ty) => ty.can_be_null(),
        None => false,
    }
}
