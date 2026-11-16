//! Diagnostics produced by resolution phases and (later) checkers.
//!
//! A [`Diagnostic`] is the FIR `KtDiagnostic`: the factory name (`FirErrors.X.name`), the
//! source element it was created on, the positioning strategy of the factory, rendered
//! arguments and severity. Positions are computed only when rendering (from the syntax tree),
//! so phases stay independent of the CST.
//!
//! Phases run in parallel and may compute data for declarations of other files lazily; every
//! diagnostic therefore carries its own file and is pushed to a shared [`DiagnosticSink`].
//! [`DiagnosticSink::into_sorted`] yields a deterministic order: (file, start, end, factory,
//! arguments), duplicates removed (FIR reports a diagnostic on the same element once).
//!
//! Positioning strategies are ports of compiler/frontend.common-psi/src/org/jetbrains/kotlin/
//! diagnostics/PositioningStrategies.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified:
//! translated to Rust over the ktrs CST.

use parking_lot::Mutex;

use ktrs_sema::hir::{FileId, Source, Src};
use ktrs_syntax::kind::SyntaxKind::{self, *};
use ktrs_syntax::{NodeId, SyntaxTree};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Severity {
    Warning,
    /// `FIXED_WARNING`: a warning whose level was set by `-Xwarning-level=NAME:warning` (not
    /// affected by `-Werror`).
    FixedWarning,
    Error,
}

/// `SourceElementPositioningStrategies` used by the ported factories.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Positioning {
    /// `DEFAULT`.
    Default,
    /// `REFERENCED_NAME_BY_QUALIFIED` (`FindReferencePositioningStrategy(true)`).
    ReferencedNameByQualified,
    /// `REFERENCE_BY_QUALIFIED` (`FindReferencePositioningStrategy(false)`).
    ReferenceByQualified,
    /// `IMPORT_LAST_NAME`.
    ImportLastName,
    /// `IMPORT_ALIAS`.
    ImportAlias,
    /// `TYPE_ARGUMENT_LIST_OR_SELF`.
    TypeArgumentListOrSelf,
    /// `SELECTOR_BY_QUALIFIED`.
    SelectorByQualified,
    /// `DEFAULT` on `import.getSourceForImportSegment(n)` (the n-th imported name segment from
    /// the end) of an import directive source.
    ImportSegmentFromLast(u8),
    /// The `KtTypeArgumentList` of the user type whose reference expression is the source
    /// (`FirTypeArgumentList.source` of a qualifier part); the source itself when it has none.
    TypeArgumentListOfQualifierPart,
    /// `VARIABLE_INITIALIZER` of kotlinc before 2.5 (light tree): the `=` of the declaration, or
    /// its last child (`LAST_CHILD`: the type of a loop parameter); never the initializer's
    /// reference.
    EqOrLastChild,
    /// A `SourceElementPositioningStrategies` entry of the checkers' factories.
    Strategy(crate::checkers::positioning::Strategy),
    /// `SYNTAX_ERROR` on the offsets of an error element (`KtOffsetsOnlySourceElement`): the
    /// element's own range; always valid.
    SyntaxError,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Diagnostic {
    pub file: FileId,
    /// The element the diagnostic was created on (`KtSourceElement`).
    pub source: Source,
    pub positioning: Positioning,
    /// FIR factory name, e.g. `UNRESOLVED_REFERENCE`.
    pub factory: &'static str,
    /// Rendered arguments (in factory parameter order).
    pub args: Vec<String>,
    pub severity: Severity,
}

impl Diagnostic {
    pub fn error(file: FileId, source: Source, positioning: Positioning, factory: &'static str, args: Vec<String>) -> Diagnostic {
        Diagnostic { file, source, positioning, factory, args, severity: Severity::Error }
    }

    /// Text range in the file according to the positioning strategy (`markElement` skips leading
    /// and trailing comments/whitespace of the element), as the diagnostic tests of the Kotlin
    /// compiler see it ([`TreeView::Psi`]). `None` for diagnostics without source.
    pub fn range(&self, tree: &SyntaxTree) -> Option<(u32, u32)> {
        self.range_in(tree, TreeView::Psi)
    }

    /// [`Diagnostic::range`] on the given view of the tree.
    pub fn range_in(&self, tree: &SyntaxTree, view: TreeView) -> Option<(u32, u32)> {
        if self.source.node.is_none() {
            return None;
        }
        let node = NodeId(self.source.node.0);
        if let Positioning::Strategy(s) = self.positioning {
            return crate::checkers::positioning::mark(tree, node, s, view);
        }
        if self.positioning == Positioning::SyntaxError {
            return Some((tree.start(node), tree.end(node)));
        }
        // `PositioningStrategy.isValid`: diagnostics on elements ending in a syntax error are
        // not reported.
        if has_syntax_errors(tree, node, view) {
            return None;
        }
        let target = match self.positioning {
            Positioning::Default => node,
            Positioning::ReferencedNameByQualified | Positioning::ReferenceByQualified => find_reference(tree, node),
            Positioning::ImportLastName => import_last_name(tree, node),
            Positioning::ImportAlias => import_alias(tree, node),
            Positioning::TypeArgumentListOrSelf => {
                let element = selector_if_qualified(tree, node).unwrap_or(node);
                tree.first_child_of_kind(element, TYPE_ARGUMENT_LIST).unwrap_or(node)
            }
            Positioning::SelectorByQualified => selector_by_qualified(tree, node),
            Positioning::TypeArgumentListOfQualifierPart => {
                tree.parent(node).and_then(|p| tree.first_child_of_kind(p, TYPE_ARGUMENT_LIST)).unwrap_or(node)
            }
            Positioning::ImportSegmentFromLast(n) => match import_segment_source(tree, self.source.node, n as usize) {
                Some(s) => NodeId(s.0),
                None => node,
            },
            Positioning::EqOrLastChild => tree
                .first_child_of_kind(node, EQ)
                .or_else(|| tree.children(node).filter(|c| !is_trivia(tree.kind(*c))).last())
                .unwrap_or(node),
            Positioning::Strategy(_) | Positioning::SyntaxError => unreachable!("handled above"),
        };
        Some(mark_element(tree, target))
    }
}

fn is_trivia(kind: SyntaxKind) -> bool {
    kind.is_trivia()
}

/// The tree a diagnostic's position and validity are computed on. kotlinc's CLI reports on the
/// light tree (`LightTreePositioningStrategy`); the diagnostic tests of the compiler test data
/// on the PSI (`PositioningStrategy`). Their validity differs for elements that end in an error
/// element (see [`has_syntax_errors`]); measured on kotlinc 2.4.21 (the mutants of the everyday
/// corpus), not derived from the light-tree builder.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TreeView {
    Psi,
    LightTree,
}

/// `hasSyntaxErrors`: the element or its last composite child (recursively) is an error element.
///
/// On the light tree (`TreeView::LightTree`) an error element after other content of an element
/// does not make it invalid: `class C(name)` (`Parameters must have type annotation` at the end
/// of the parameter) gets VALUE_PARAMETER_WITHOUT_EXPLICIT_TYPE from kotlinc, a `do { }` without
/// `while` NO_RETURN_IN_FUNCTION_WITH_BLOCK_BODY, `val x` at the end of a file
/// MUST_BE_INITIALIZED_OR_BE_ABSTRACT. An element that begins with an error element (a reference
/// without a name) stays invalid.
pub fn has_syntax_errors(tree: &SyntaxTree, node: NodeId, view: TreeView) -> bool {
    if tree.kind(node) == ERROR_ELEMENT {
        return true;
    }
    let children: Vec<NodeId> = tree.children(node).filter(|c| !tree.kind(*c).is_trivia()).collect();
    let last_composite = children
        .iter()
        .enumerate()
        .filter(|(i, c)| match tree.kind(**c) {
            ERROR_ELEMENT => view == TreeView::Psi || *i == 0,
            k => !k.is_token(),
        })
        .map(|(_, c)| *c)
        .last();
    match last_composite {
        Some(c) => has_syntax_errors(tree, c, view),
        None => false,
    }
}

/// `markElement`: element range without leading/trailing comments and whitespace children.
pub fn mark_element(tree: &SyntaxTree, node: NodeId) -> (u32, u32) {
    fn start(tree: &SyntaxTree, node: NodeId) -> u32 {
        match tree.children(node).find(|c| !is_trivia(tree.kind(*c))) {
            Some(c) => start(tree, c),
            None => tree.start(node),
        }
    }
    fn end(tree: &SyntaxTree, node: NodeId) -> u32 {
        let children: Vec<NodeId> = tree.children(node).collect();
        match children.into_iter().rev().find(|c| !is_trivia(tree.kind(*c))) {
            Some(c) => end(tree, c),
            None => tree.end(node),
        }
    }
    (start(tree, node), end(tree, node))
}

fn selector_if_qualified(tree: &SyntaxTree, node: NodeId) -> Option<NodeId> {
    match tree.kind(node) {
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => tree.child_nodes(node).filter(|c| !is_trivia(tree.kind(*c))).last(),
        _ => None,
    }
}

/// `SELECTOR_BY_QUALIFIED`.
fn selector_by_qualified(tree: &SyntaxTree, node: NodeId) -> NodeId {
    match tree.kind(node) {
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => selector_if_qualified(tree, node).map(|s| selector_by_qualified(tree, s)).unwrap_or(node),
        IMPORT_DIRECTIVE => match tree.first_child_of_kind(node, IMPORT_ALIAS).and_then(|a| tree.first_child_of_kind(a, IDENTIFIER)) {
            Some(id) => id,
            None => imported_reference(tree, node).map(|r| selector_by_qualified(tree, r)).unwrap_or(node),
        },
        TYPE_REFERENCE => {
            // `typeElement?.getReferencedTypeExpression()`
            let mut el = tree.child_nodes(node).find(|c| matches!(tree.kind(*c), USER_TYPE | NULLABLE_TYPE));
            while let Some(e) = el {
                match tree.kind(e) {
                    USER_TYPE => return tree.first_child_of_kind(e, REFERENCE_EXPRESSION).unwrap_or(node),
                    NULLABLE_TYPE => el = tree.child_nodes(e).find(|c| matches!(tree.kind(*c), USER_TYPE | NULLABLE_TYPE)),
                    _ => break,
                }
            }
            node
        }
        _ => node,
    }
}

/// `FindReferencePositioningStrategy.mark` for the element kinds header phases report on.
fn find_reference(tree: &SyntaxTree, node: NodeId) -> NodeId {
    match tree.kind(node) {
        DOT_QUALIFIED_EXPRESSION | SAFE_ACCESS_EXPRESSION => match selector_if_qualified(tree, node) {
            Some(s) if tree.kind(s) == CALL_EXPRESSION => tree.child_nodes(s).next().unwrap_or(s),
            Some(s) if tree.kind(s) == REFERENCE_EXPRESSION => s,
            _ => node,
        },
        CALL_EXPRESSION => tree.child_nodes(node).next().unwrap_or(node),
        ANNOTATION_ENTRY => tree.first_child_of_kind(node, CONSTRUCTOR_CALLEE).unwrap_or(node),
        TYPE_REFERENCE => match tree.child_nodes(node).find(|c| tree.kind(*c) == NULLABLE_TYPE) {
            Some(n) => tree.child_nodes(n).find(|c| matches!(tree.kind(*c), USER_TYPE | FUNCTION_TYPE | DYNAMIC_TYPE)).unwrap_or(node),
            None => node,
        },
        IMPORT_DIRECTIVE => imported_reference(tree, node).unwrap_or(node),
        _ => node,
    }
}

fn imported_reference(tree: &SyntaxTree, import: NodeId) -> Option<NodeId> {
    tree.child_nodes(import).find(|c| matches!(tree.kind(*c), DOT_QUALIFIED_EXPRESSION | REFERENCE_EXPRESSION))
}

fn import_last_name(tree: &SyntaxTree, node: NodeId) -> NodeId {
    if tree.kind(node) != IMPORT_DIRECTIVE {
        return node;
    }
    match imported_reference(tree, node) {
        Some(r) if tree.kind(r) == DOT_QUALIFIED_EXPRESSION => selector_if_qualified(tree, r).unwrap_or(r),
        Some(r) => r,
        None => node,
    }
}

fn import_alias(tree: &SyntaxTree, node: NodeId) -> NodeId {
    if let Some(alias) = tree.first_child_of_kind(node, IMPORT_ALIAS) {
        if let Some(id) = tree.first_child_of_kind(alias, IDENTIFIER) {
            return id;
        }
    }
    import_last_name(tree, node)
}

/// `FirImport.getSourceForImportSegment(indexFromLast)`: the reference expression of the
/// `indexFromLast`-th segment of the imported name counted from the end (0 = last).
pub fn import_segment_source(tree: &SyntaxTree, import: Src, index_from_last: usize) -> Option<Src> {
    let mut cur = imported_reference(tree, NodeId(import.0))?;
    for _ in 0..index_from_last {
        if tree.kind(cur) != DOT_QUALIFIED_EXPRESSION {
            return None;
        }
        cur = tree.child_nodes(cur).find(|c| !is_trivia(tree.kind(*c)))?;
    }
    let seg = if tree.kind(cur) == DOT_QUALIFIED_EXPRESSION { selector_if_qualified(tree, cur)? } else { cur };
    Some(Src(seg.0))
}

/// Shared, thread-safe diagnostic collector.
#[derive(Default)]
pub struct DiagnosticSink {
    diagnostics: Mutex<Vec<Diagnostic>>,
}

impl DiagnosticSink {
    pub fn new() -> DiagnosticSink {
        DiagnosticSink::default()
    }

    pub fn report(&self, d: Diagnostic) {
        self.diagnostics.lock().push(d);
    }

    pub fn report_all(&self, ds: impl IntoIterator<Item = Diagnostic>) {
        let mut g = self.diagnostics.lock();
        g.extend(ds);
    }

    pub fn len(&self) -> usize {
        self.diagnostics.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// All diagnostics in deterministic order, without duplicates.
    pub fn take_sorted(&self) -> Vec<Diagnostic> {
        let mut v = std::mem::take(&mut *self.diagnostics.lock());
        v.sort_by(|a, b| {
            (a.file, a.source.node, a.factory, &a.args, a.positioning).cmp(&(b.file, b.source.node, b.factory, &b.args, b.positioning))
        });
        v.dedup_by(|a, b| a.file == b.file && a.source.node == b.source.node && a.factory == b.factory && a.args == b.args);
        v
    }
}

/// The syntax errors of a file, in document order: one `SYNTAX` diagnostic per error element the
/// parser left behind (`KotlinLightParser.checkOrReportSyntaxErrors` with
/// `DiagnosticReporter.toKotlinParsingErrorListener`). The argument is rendered as by
/// `OPTIONAL_COLON_TO_STRING`.
pub fn syntax_errors(file: FileId, tree: &SyntaxTree) -> Vec<Diagnostic> {
    tree.errors()
        .map(|(node, message)| {
            let argument = if message.is_empty() { String::new() } else { format!(": {message}") };
            Diagnostic::error(file, Source::real(Src(node.0)), Positioning::SyntaxError, "SYNTAX", vec![argument])
        })
        .collect()
}
