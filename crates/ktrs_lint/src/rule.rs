//! Rule API.
//!
//! A rule is instantiated once per configuration (`RuleProvider::create`) and then checks
//! files concurrently. Instead of per-rule visitors, the engine indexes a file's nodes by
//! kind once; rules iterate the kinds they care about (`ctx.nodes(kind)`), which keeps the
//! per-file cost of hundreds of rules close to a single tree walk.

use ktrs_syntax::{NodeId, SyntaxKind, SyntaxTree};

use crate::config::Config;
use crate::line_index::LineIndex;

/// Static description of a rule.
#[derive(Clone, Debug)]
pub struct RuleMeta {
    /// Rule id as used in config and `@Suppress` (e.g. `MagicNumber`).
    pub id: &'static str,
    /// Rule set id (e.g. `style`, `ktlint`).
    pub rule_set: &'static str,
    pub description: &'static str,
    pub active_by_default: bool,
    /// Needs resolved types (detekt `@RequiresAnalysisApi`).
    pub requires_types: bool,
    pub autocorrect: bool,
}

/// A text edit for autocorrection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: u32,
    pub end: u32,
    pub replacement: String,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub rule: &'static str,
    pub rule_set: &'static str,
    /// Element the finding is attached to (`Entity.ktElement`); used for `@Suppress` lookup.
    pub element: NodeId,
    /// Reported text range (byte offsets).
    pub start: u32,
    pub end: u32,
    pub message: String,
    pub edits: Vec<Edit>,
    /// The rule can autocorrect this finding (ktlint `canBeAutoCorrected`).
    pub correctable: bool,
}

pub trait Rule: Send + Sync {
    fn meta(&self) -> &RuleMeta;
    fn check(&self, ctx: &mut FileContext<'_>);
}

/// Creates configured rule instances.
pub struct RuleProvider {
    pub meta: RuleMeta,
    pub create: fn(meta: &RuleMeta, config: &Config) -> Box<dyn Rule>,
}

/// Per-file context given to rules.
pub struct FileContext<'a> {
    pub path: &'a str,
    /// Path relative to the project base, `./`-prefixed (as matched by detekt filters).
    pub rel_path: &'a str,
    pub tree: &'a SyntaxTree,
    pub lines: &'a LineIndex,
    pub(crate) kind_index: &'a KindIndex,
    pub(crate) findings: Vec<Finding>,
    pub(crate) current: Option<&'a RuleMeta>,
    /// Whether autocorrect edits should be produced.
    pub autocorrect: bool,
    pub(crate) semantic: Option<&'a dyn ktrs_semantic::SemanticBackend>,
    /// Unique per linted file (never 0), so per-file data can be shared by the rules of a file.
    pub(crate) file_serial: u64,
}

impl<'a> FileContext<'a> {
    #[inline]
    pub fn text(&self) -> &'a str {
        self.tree.text()
    }
    /// The resolved semantic model of the file. Always `Some` for rules with
    /// `RuleMeta::requires_types` (they only run with type resolution, like detekt's
    /// `RequiresAnalysisApi` rules in `--analysis-mode full`); `None` for other rules when the
    /// file is linted without type resolution.
    #[inline]
    pub fn semantic(&self) -> Option<ktrs_semantic::Semantic<'a>> {
        self.semantic.map(ktrs_semantic::Semantic::new)
    }
    /// All nodes of `kind` in preorder.
    #[inline]
    pub fn nodes(&self, kind: SyntaxKind) -> &'a [NodeId] {
        self.kind_index.get(kind)
    }
    /// Report a finding on `element` covering the element's text.
    pub fn report(&mut self, element: NodeId, message: impl Into<String>) {
        let n = self.tree.node(element);
        self.report_range(element, n.start, n.end, message);
    }
    /// Report a finding on `element` at a custom range.
    pub fn report_range(&mut self, element: NodeId, start: u32, end: u32, message: impl Into<String>) {
        let meta = self.current.expect("report outside of a rule");
        self.findings.push(Finding {
            rule: meta.id,
            rule_set: meta.rule_set,
            element,
            start,
            end,
            message: message.into(),
            edits: Vec::new(),
            correctable: false,
        });
    }
    pub fn report_with_fix(&mut self, element: NodeId, start: u32, end: u32, message: impl Into<String>, edits: Vec<Edit>) {
        self.report_range(element, start, end, message);
        let f = self.findings.last_mut().unwrap();
        f.correctable = true;
        if self.autocorrect {
            f.edits = edits;
        }
    }
}

/// Node ids grouped by kind (counting sort over the preorder array).
pub struct KindIndex {
    offsets: Vec<u32>,
    ids: Vec<NodeId>,
}

impl KindIndex {
    pub fn build(tree: &SyntaxTree) -> KindIndex {
        let n_kinds = SyntaxKind::__LAST as usize + 1;
        let mut counts = vec![0u32; n_kinds + 1];
        for i in 0..tree.len() as u32 {
            counts[tree.kind(NodeId(i)) as usize + 1] += 1;
        }
        for i in 1..counts.len() {
            counts[i] += counts[i - 1];
        }
        let mut fill = counts.clone();
        let mut ids = vec![NodeId(0); tree.len()];
        for i in 0..tree.len() as u32 {
            let slot = &mut fill[tree.kind(NodeId(i)) as usize];
            ids[*slot as usize] = NodeId(i);
            *slot += 1;
        }
        KindIndex { offsets: counts, ids }
    }
    #[inline]
    pub fn get(&self, kind: SyntaxKind) -> &[NodeId] {
        let k = kind as usize;
        &self.ids[self.offsets[k] as usize..self.offsets[k + 1] as usize]
    }
}
