//! Port of compiler/fir/semantics.api/src/org/jetbrains/kotlin/fir/resolve/dfa/cfg/CFGNodeRenderer.kt
//! and ControlFlowGraphRenderer.kt from the Kotlin project (Copyright 2010-2026 JetBrains s.r.o.
//! and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated to Rust.
//!
//! Produces the `.dot` dumps of `// DUMP_CFG` tests. Rendering of FIR elements inside labels
//! (`FirRenderer` output such as `R|<local>/s|`) belongs to body resolution: it is asked through
//! [`CfgRenderHost`].

use std::fmt::Write as _;

use rustc_hash::FxHashMap;

use ktrs_sema::hir::{FileId, HirFile};
use ktrs_sema::name::ClassId;

use super::builder::hir_decl;
use super::*;
use crate::dfa::host::{DeclKey, ExprRef};
use crate::dfa::variables::DataFlowVariable;

/// FIR rendering of node elements.
pub trait CfgRenderHost {
    fn hir_file(&self) -> &HirFile;
    /// `FirFile.name` (`foo.kt`).
    fn file_name(&self, file: FileId) -> String;
    /// `FirRenderer(annotationRenderer = null, callArgumentsRenderer = FirCallNoArgumentsRenderer()).renderElementAsString(e)`.
    fn render_element(&self, e: ExprRef) -> String;
    /// The same renderer applied to `calleeReference` (`None` when there is no callee reference).
    fn render_callee_reference(&self, e: ExprRef) -> Option<String>;
    /// `e.render()` (default `FirRenderer`).
    fn render(&self, e: ExprRef) -> String;
    /// `renderAsCallableDeclarationString(property)`.
    fn render_callable_declaration(&self, d: DeclKey) -> String;
    /// `FirResolvedQualifier.classId`.
    fn resolved_qualifier_class_id(&self, e: ExprRef) -> Option<ClassId>;
    /// `operation.operator` of a comparison or equality operator call.
    fn operator_token(&self, e: ExprRef) -> String;
    /// Label name of a loop.
    fn loop_label(&self, l: LoopRef) -> Option<String>;
    /// `fir.symbol.callableId` of a function (`FunctionExitNode.label`).
    fn render_callable_id(&self, function: DeclKey) -> String;
}

/// `ControlFlowGraphRenderOptions`.
#[derive(Default)]
pub struct RenderOptions {
    pub render_levels: bool,
    pub render_flow: bool,
}

/// `CFGNode.render()`.
pub fn render_node<R: CfgRenderHost + ?Sized>(cfg: &Cfg, r: &R, n: NodeId) -> String {
    let owner_name = || cfg.graph(cfg.node(n).owner).name.clone();
    let name = |d: DeclKey| hir_decl(r.hir_file(), d).name.as_str().to_string();
    let op = |is_and: bool| if is_and { "&&" } else { "||" };
    let loop_type = |l: &LoopRef| if l.is_do_while { "do-while" } else { "while" };
    match cfg.kind(n) {
        NodeKind::FunctionEnter { .. } => format!("Enter function {}", owner_name()),
        NodeKind::FunctionExit { .. } => format!("Exit function {}", owner_name()),
        NodeKind::LocalFunctionDeclaration { .. } => "Local function declaration".into(),
        NodeKind::BlockEnter { .. } => "Enter block".into(),
        NodeKind::BlockExit { .. } => "Exit block".into(),
        NodeKind::WhenEnter { .. } => "Enter when".into(),
        NodeKind::WhenBranchConditionEnter { is_else, .. } => format!("Enter when branch condition {}", if *is_else { "\"else\"" } else { "" }),
        NodeKind::WhenBranchConditionExit { .. } => "Exit when branch condition".into(),
        NodeKind::WhenBranchResultEnter { .. } => "Enter when branch result".into(),
        NodeKind::WhenBranchResultExit { .. } => "Exit when branch result".into(),
        NodeKind::WhenSyntheticElseBranch { .. } => "Synthetic else branch".into(),
        NodeKind::WhenExit { .. } => "Exit when".into(),
        NodeKind::LoopEnter { loop_ } => format!("Enter {} loop", loop_type(loop_)),
        NodeKind::LoopBlockEnter { .. } => "Enter loop block".into(),
        NodeKind::LoopBlockExit { .. } => "Exit loop block".into(),
        NodeKind::LoopConditionEnter { .. } => "Enter loop condition".into(),
        NodeKind::LoopConditionExit { .. } => "Exit loop condition".into(),
        NodeKind::LoopExit { loop_ } => format!("Exit {} loop", loop_type(loop_)),
        NodeKind::QualifiedAccess { expr } => format!("Access variable {}", r.render_callee_reference(*expr).unwrap_or_else(|| "null".into())),
        NodeKind::ResolvedQualifier { expr } => {
            format!("Access qualifier {}", r.resolved_qualifier_class_id(*expr).map(|c| c.as_string()).unwrap_or_else(|| "null".into()))
        }
        NodeKind::ComparisonExpression { expr } => format!("Comparison {}", r.operator_token(*expr)),
        NodeKind::TypeOperatorCall { expr } => format!("Type operator: \"{}\"", r.render_element(*expr)),
        NodeKind::SmartCastExpressionExit { expr } => format!("Smart cast: \"{}\"", r.render_element(*expr)),
        NodeKind::EqualityOperatorCall { expr } => format!("Equality operator {}", r.operator_token(*expr)),
        NodeKind::Jump { expr, .. } => format!("Jump: {}", r.render(*expr)),
        NodeKind::Stub => "Stub".into(),
        NodeKind::CheckNotNullCall { expr } => format!("Check not null: {}", r.render_element(*expr)),
        NodeKind::LiteralExpression { expr } => format!("Const: {}", r.render(*expr)),
        NodeKind::VariableDeclarationEnter { property } => format!("Enter variable declaration: {}", r.render_callable_declaration(*property)),
        NodeKind::VariableDeclarationExit { property } => format!("Exit variable declaration: {}", r.render_callable_declaration(*property)),
        NodeKind::VariableAssignment { expr } => format!("Assignment: {}", r.render_callee_reference(*expr).unwrap_or_else(|| "null".into())),
        NodeKind::FunctionCallArgumentsEnter { .. } => "Function call arguments enter".into(),
        NodeKind::FunctionCallArgumentsExit { .. } => "Function call arguments exit".into(),
        NodeKind::FunctionCallEnter { call } => format!("Function call enter: {}", r.render_element(*call)),
        NodeKind::FunctionCallExit { call } => format!("Function call exit: {}", r.render_element(*call)),
        NodeKind::DelegatedConstructorCall { expr } => format!("Delegated constructor call: {}", r.render_element(*expr)),
        NodeKind::StringConcatenationCall { expr } => format!("String concatenation call: {}", r.render_element(*expr)),
        NodeKind::ThrowException { expr } => format!("Throw: {}", r.render_element(*expr)),
        NodeKind::TryExpressionEnter { .. } => "Try expression enter".into(),
        NodeKind::TryMainBlockEnter { .. } => "Try main block enter".into(),
        NodeKind::TryMainBlockExit { .. } => "Try main block exit".into(),
        NodeKind::CatchClauseEnter { .. } => "Catch enter".into(),
        NodeKind::CatchClauseExit { .. } => "Catch exit".into(),
        NodeKind::FinallyBlockEnter { .. } => "Enter finally".into(),
        NodeKind::FinallyBlockExit { .. } => "Exit finally".into(),
        NodeKind::TryExpressionExit { .. } => "Try expression exit".into(),
        NodeKind::BooleanOperatorEnter { is_and, .. } => format!("Enter {}", op(*is_and)),
        NodeKind::BooleanOperatorExitLeftOperand { is_and, .. } => format!("Exit left part of {}", op(*is_and)),
        NodeKind::BooleanOperatorEnterRightOperand { is_and, .. } => format!("Enter right part of {}", op(*is_and)),
        NodeKind::BooleanOperatorExit { is_and, .. } => format!("Exit {}", op(*is_and)),
        NodeKind::PropertyInitializerEnter { .. } => "Enter property".into(),
        NodeKind::PropertyInitializerExit { .. } => "Exit property".into(),
        NodeKind::DelegateExpressionExit { .. } => "Exit property delegate".into(),
        NodeKind::FieldInitializerEnter { .. } => "Enter field".into(),
        NodeKind::FieldInitializerExit { .. } => "Exit field".into(),
        NodeKind::InitBlockEnter { .. } => "Enter init block".into(),
        NodeKind::InitBlockExit { .. } => "Exit init block".into(),
        NodeKind::EnterSafeCall { .. } => "Enter safe call".into(),
        NodeKind::ExitSafeCall { .. } => "Exit safe call".into(),
        NodeKind::WhenSubjectExpressionExit { .. } => "Exit $subj".into(),
        NodeKind::SplitPostponedLambdas { .. } => "Postponed enter to lambda".into(),
        NodeKind::PostponedLambdaExit { .. } => "Postponed exit from lambda".into(),
        NodeKind::MergePostponedLambdaExits { .. } => "Merge postponed lambda exits".into(),
        NodeKind::AnonymousFunctionExpression { .. } => "Exit anonymous function expression".into(),
        NodeKind::AnonymousFunctionCapture { .. } => "Anonymous function capture".into(),
        NodeKind::FileEnter { file } => format!("Enter file {}", r.file_name(*file)),
        NodeKind::FileExit { file } => format!("Exit file {}", r.file_name(*file)),
        NodeKind::ClassEnter { .. } => format!("Enter class {}", owner_name()),
        NodeKind::ClassExit { .. } => format!("Exit class {}", owner_name()),
        NodeKind::StaticEnter { .. } => format!("Enter static {}", owner_name()),
        NodeKind::StaticExit { .. } => format!("Exit static {}", owner_name()),
        NodeKind::LocalClassExit { .. } => "Local class declaration".into(),
        NodeKind::EnumEntryEnter { .. } => format!("Enter enum entry {}", owner_name()),
        NodeKind::EnumEntryExit { .. } => format!("Exit enum entry {}", owner_name()),
        NodeKind::AnonymousObjectEnter { .. } => "Enter anonymous object".into(),
        NodeKind::AnonymousObjectExpressionExit { .. } => "Exit anonymous object expression".into(),
        NodeKind::FakeExpressionTerminal => "Enter or exit fake expression".into(),
        NodeKind::EnterValueParameter { parameter } | NodeKind::EnterDefaultArguments { parameter } => format!("Enter default value of {}", name(*parameter)),
        NodeKind::ExitDefaultArguments { parameter } | NodeKind::ExitValueParameter { parameter } => format!("Exit default value of {}", name(*parameter)),
        NodeKind::ElvisLhsExit { .. } => "Exit lhs of ?:".into(),
        NodeKind::ElvisLhsIsNotNull { .. } => "Lhs of ?: is not null".into(),
        NodeKind::ElvisRhsEnter { .. } => "Enter rhs of ?:".into(),
        NodeKind::ElvisExit { .. } => "Exit ?:".into(),
        NodeKind::CallableReference { expr } => format!("Callable reference: {}", r.render_element(*expr)),
        NodeKind::GetClassCall { .. } => "::class call".into(),
    }
}

/// `EdgeLabel.label`.
pub fn edge_label<R: CfgRenderHost + ?Sized>(cfg: &Cfg, r: &R, label: EdgeLabel) -> Option<String> {
    match label {
        EdgeLabel::NormalPath => None,
        EdgeLabel::UncaughtExceptionPath => Some("onUncaughtException".into()),
        EdgeLabel::PostponedPath => Some("Postponed".into()),
        EdgeLabel::CapturedByValue => Some("CapturedByValue".into()),
        EdgeLabel::Node(n) => Some(match cfg.kind(n) {
            NodeKind::FunctionExit { function } => format!("return@{}", r.render_callable_id(*function)),
            NodeKind::LoopConditionEnter { loop_, .. } => match r.loop_label(*loop_) {
                Some(l) => format!("continue@{}", l),
                None => "continue".into(),
            },
            NodeKind::LoopExit { loop_ } => match r.loop_label(*loop_) {
                Some(l) => format!("break@{}", l),
                None => "break".into(),
            },
            k => panic!("not an edge label: {:?}", k),
        }),
    }
}

struct Renderer<'a, R: ?Sized> {
    cfg: &'a Cfg,
    r: &'a R,
    options: &'a RenderOptions,
    out: String,
    indent: usize,
    node_counter: usize,
    cluster_counter: usize,
    synthetic_indices: FxHashMap<ExprRef, usize>,
}

impl<'a, R: CfgRenderHost + ?Sized> Renderer<'a, R> {
    fn line(&mut self, s: &str) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn render_partial_graph(&mut self, g: GraphId) {
        let topo = topological(self.cfg, g);
        let mut nodes: FxHashMap<NodeId, usize> = FxHashMap::default();
        let mut ordered = Vec::with_capacity(topo.len());
        for n in topo {
            nodes.insert(n, self.node_counter);
            ordered.push((n, self.node_counter));
            self.node_counter += 1;
        }
        let min_level = self.cfg.node(self.cfg.graph(g).enter_node).level;
        let renderable: Vec<(NodeId, usize)> = ordered.iter().copied().filter(|(n, _)| self.cfg.node(*n).level >= min_level).collect();
        self.render_nodes(&renderable);
        self.render_edges(&ordered, &nodes);
        self.out.push('\n');
    }

    fn render_nodes(&mut self, nodes: &[(NodeId, usize)]) {
        let mut color = "red";
        for &(node, index) in nodes {
            let kind = self.cfg.kind(node);
            if kind.is_enter_node_marker() {
                self.line(&format!("subgraph cluster_{} {{", self.cluster_counter));
                self.cluster_counter += 1;
                self.indent += 1;
                self.line(&format!("color={}", color));
                color = "blue";
            }
            let mut attributes = Vec::new();
            let name = render_node(self.cfg, self.r, node);
            let header = if self.options.render_levels { format!("{} [{}]", name, self.cfg.node(node).level) } else { name };
            let flow_info = if self.options.render_flow && self.cfg.flow_initialized(node) { self.render_flow(node) } else { String::new() };
            if !flow_info.is_empty() {
                attributes.push(format!(
                    "label=< <TABLE BORDER=\"0\"><TR><TD>{}</TD></TR><TR><TD ALIGN=\"LEFT\" BALIGN=\"LEFT\">{}</TD></TR></TABLE> >",
                    html(&header),
                    flow_info
                ));
            } else {
                attributes.push(format!("label=\"{}\"", header.replace('"', "")));
            }
            let graph = self.cfg.graph(self.cfg.node(node).owner);
            let fill = if self.cfg.is_dead(node) {
                Some("gray")
            } else if node == graph.enter_node || node == graph.exit_node {
                Some("red")
            } else if kind.is_union() {
                Some("yellow")
            } else {
                None
            };
            if let Some(c) = fill {
                attributes.push("style=\"filled\"".into());
                attributes.push(format!("fillcolor={}", c));
            }
            self.line(&format!("{} [{}];", index, attributes.join(" ")));
            if kind.is_exit_node_marker() {
                self.indent -= 1;
                self.line("}");
            }
        }
    }

    fn edge_style(&self, e: Edge) -> Option<String> {
        let mut parts = Vec::new();
        if !e.kind.used_in_dfa() && !e.kind.used_in_dead_dfa() {
            parts.push("color=green".to_string());
        } else if !e.kind.used_in_cfa() {
            parts.push("color=red".to_string());
        }
        if e.kind.is_dead() {
            parts.push("style=dotted".to_string());
        } else if e.kind.is_back() {
            parts.push("style=dashed".to_string());
        }
        if let Some(l) = edge_label(self.cfg, self.r, e.label) {
            parts.push(format!("label=\"{}\"", l));
        }
        (!parts.is_empty()).then(|| format!("[{}]", parts.join(" ")))
    }

    fn render_edges(&mut self, ordered: &[(NodeId, usize)], nodes: &FxHashMap<NodeId, usize>) {
        for &(node, index) in ordered {
            let mut groups: Vec<(Option<String>, Vec<usize>)> = Vec::new();
            for &next in &self.cfg.node(node).following_nodes {
                let style = self.edge_style(self.cfg.edge_to(node, next));
                let idx = *nodes.get(&next).expect("following node not rendered");
                match groups.iter_mut().find(|(s, _)| *s == style) {
                    Some((_, v)) => v.push(idx),
                    None => groups.push((style, vec![idx])),
                }
            }
            // `sortedBy { it.key }`: nulls first, then string order.
            groups.sort_by(|a, b| a.0.cmp(&b.0));
            for (style, mut group) in groups {
                group.sort_unstable();
                let list = group.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ");
                match style {
                    Some(s) => self.line(&format!("{} -> {{{}}} {};", index, list, s)),
                    None => self.line(&format!("{} -> {{{}}};", index, list)),
                }
            }
            let mut sub: Vec<usize> = self.cfg.sub_graphs(node).iter().filter_map(|g| nodes.get(&self.cfg.graph(*g).enter_node).copied()).collect();
            if !sub.is_empty() {
                sub.sort_unstable();
                let list = sub.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(" ");
                self.line(&format!("{} -> {{{}}} [style=dashed];", index, list));
            }
        }
    }

    fn variable_name(&mut self, v: &DataFlowVariable) -> String {
        match v {
            DataFlowVariable::Real(r) => html(&format!("{:?}", r)),
            DataFlowVariable::Synthetic(e) => {
                let len = self.synthetic_indices.len();
                format!("#{}", *self.synthetic_indices.entry(*e).or_insert(len))
            }
        }
    }

    /// `PersistentFlow.renderHtmlLike()`.
    fn render_flow(&mut self, node: NodeId) -> String {
        let flow = self.cfg.flow(node).clone();
        let mut outputs: Vec<(String, String)> = Vec::new();
        for variable in flow.all_variables_for_debug() {
            let name = self.variable_name(&variable);
            let mut text = format!("<BR/><B>{}</B>", name);
            match &variable {
                DataFlowVariable::Real(r) => {
                    let aliased = flow.unwrap_real_variable(r);
                    if &aliased != r {
                        let _ = write!(text, " = {}", html(&format!("{:?}", aliased)));
                    } else if let Some(s) = flow.get_type_statement(&variable) {
                        let _ = write!(text, ": {}", html(&s.render_type()));
                    }
                }
                DataFlowVariable::Synthetic(e) => {
                    let _ = write!(text, " = '{}'", html(&self.r.render(*e)));
                }
            }
            let mut imps: Vec<(String, String)> = Vec::new();
            if let Some(list) = flow.get_implications(&variable) {
                for i in list.iter() {
                    let effect_name = self.variable_name(i.effect.variable());
                    let effect = match &i.effect {
                        crate::dfa::statements::Statement::Operation(o) => format!("{} {}", effect_name, html(o.operation.render())),
                        crate::dfa::statements::Statement::Type(t) => format!("{}: {}", effect_name, html(&t.render_type())),
                    };
                    imps.push((effect_name, format!("<BR/> {} =&gt; {}", html(i.condition.operation.render()), effect)));
                }
            }
            imps.sort();
            for (_, t) in imps {
                text.push_str(&t);
            }
            text.push_str("<BR/>");
            outputs.push((name, text));
        }
        outputs.sort();
        outputs.into_iter().map(|(_, t)| t).collect()
    }
}

fn html(s: &str) -> String {
    s.replace('&', "&amp;").replace('>', "&gt;").replace('<', "&lt;").replace('\n', "<BR/>")
}

/// `ControlFlowGraph.topological()`: all nodes reachable from the enter node (subgraphs
/// included), in topological order (non-recursive DFS).
pub fn topological(cfg: &Cfg, g: GraphId) -> Vec<NodeId> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Visiting,
        Visited,
    }
    let mut states: FxHashMap<NodeId, State> = FxHashMap::default();
    let mut stack = vec![cfg.graph(g).enter_node];
    let mut out = Vec::new();
    while let Some(&node) = stack.last() {
        match states.get(&node).copied() {
            None => {
                states.insert(node, State::Visiting);
                for &next in cfg.node(node).following_nodes.iter().rev() {
                    if !states.contains_key(&next) {
                        stack.push(next);
                    }
                }
            }
            Some(State::Visiting) => {
                states.insert(node, State::Visited);
                stack.pop();
                out.push(node);
            }
            Some(State::Visited) => {
                stack.pop();
            }
        }
    }
    out.reverse();
    out
}

/// `renderCompleteGraph` + `renderPartialGraph` for each root graph (`FirElement.renderControlFlowGraphTo`:
/// roots are the graphs that are not subgraphs, in FIR tree order).
pub fn render_graphs<R: CfgRenderHost + ?Sized>(cfg: &Cfg, r: &R, graph_name: &str, roots: &[GraphId], options: &RenderOptions) -> String {
    let mut sanitized = graph_name.replace('.', "_");
    if sanitized.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        sanitized.insert(0, '_');
    }
    let mut rd = Renderer { cfg, r, options, out: String::new(), indent: 0, node_counter: 0, cluster_counter: 0, synthetic_indices: FxHashMap::default() };
    rd.line(&format!("digraph {} {{", sanitized));
    rd.indent += 1;
    rd.line("graph [nodesep=3]");
    rd.line("node [shape=box penwidth=2]");
    rd.line("edge [penwidth=2]");
    rd.out.push('\n');
    for &g in roots {
        rd.render_partial_graph(g);
    }
    rd.indent -= 1;
    rd.line("}");
    rd.out
}

/// Root graphs (not subgraphs, not discarded/fake) in creation order.
pub fn root_graphs(cfg: &Cfg) -> Vec<GraphId> {
    (0..cfg.graphs.len() as u32)
        .map(GraphId)
        .filter(|g| {
            let graph = cfg.graph(*g);
            graph.declaration != GraphOwner::None && !graph.nodes.is_empty() && !cfg.is_sub_graph(*g)
        })
        .collect()
}
