//! Port of compiler/fir/checkers/checkers.api/src/org/jetbrains/kotlin/fir/analysis/cfa/util/
//! {PathAwareControlFlowGraphVisitor,EventCollectingControlFlowGraphVisitor,CfgTraverser}.kt and
//! `MarkedEventOccurrencesRange` of core/compiler.common/src/org/jetbrains/kotlin/contracts/
//! description/EventOccurrencesRange.kt from the Kotlin project (Copyright 2010-2026 JetBrains
//! s.r.o. and Kotlin Programming Language contributors, Apache License 2.0). Modified: translated
//! to Rust; the visitor is the trait [`EventCollector`] (only the forward direction is used);
//! events are indices of the tracked variables and the persistent maps are small sorted vectors
//! shared by reference between the nodes that do not change them.

use std::rc::Rc;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use crate::dfa::cfg::{Cfg, Edge, EdgeLabel, GraphId, NodeId, NodeKind};
use crate::dfa::contracts::EventOccurrencesRange;

/// `EventOccurrencesRangeAtNode` with its `MarkedEventOccurrencesRange`: events that happen at
/// most once carry their location.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct RangeAtNode {
    pub range: EventOccurrencesRange,
    /// `MarkedEventOccurrencesRange.location` (`AtMostOnce` and `ExactlyOnce` only).
    pub location: Option<NodeId>,
    /// The variable, though initialized, was read before it was written.
    pub must_be_lateinit: bool,
}

impl RangeAtNode {
    /// `EventOccurrencesRange.at(marker)`.
    pub fn at(range: EventOccurrencesRange, marker: Option<NodeId>, must_be_lateinit: bool) -> RangeAtNode {
        let location = match range {
            EventOccurrencesRange::AtMostOnce | EventOccurrencesRange::ExactlyOnce => Some(marker.expect("an event that happens at most once requires a location")),
            _ => None,
        };
        RangeAtNode { range, location, must_be_lateinit }
    }

    pub fn exactly_once(node: NodeId) -> RangeAtNode {
        RangeAtNode { range: EventOccurrencesRange::ExactlyOnce, location: Some(node), must_be_lateinit: false }
    }
}

/// An event: the index of a tracked variable.
pub(super) type Event = u32;

/// `EventOccurrencesRangeInfo`: sorted by event.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) struct Info(Vec<(Event, RangeAtNode)>);

impl Info {
    pub fn get(&self, e: Event) -> Option<&RangeAtNode> {
        self.0.binary_search_by_key(&e, |(k, _)| *k).ok().map(|i| &self.0[i].1)
    }
    pub fn iter(&self) -> impl Iterator<Item = (Event, &RangeAtNode)> {
        self.0.iter().map(|(k, v)| (*k, v))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    fn put(&mut self, e: Event, r: RangeAtNode) {
        match self.0.binary_search_by_key(&e, |(k, _)| *k) {
            Ok(i) => self.0[i].1 = r,
            Err(i) => self.0.insert(i, (e, r)),
        }
    }
    fn remove(&mut self, e: Event) {
        if let Ok(i) = self.0.binary_search_by_key(&e, |(k, _)| *k) {
            self.0.remove(i);
        }
    }
}

/// `PathAwareControlFlowInfo`: the info per label a node is reached with. A completely empty
/// value is not the same as empty info on the normal path.
#[derive(Clone, Debug, Default)]
pub(super) struct PathInfo(SmallVec<[(EdgeLabel, Rc<Info>); 1]>);

impl PartialEq for PathInfo {
    fn eq(&self, other: &PathInfo) -> bool {
        self.0.len() == other.0.len() && self.0.iter().all(|(l, i)| other.get(*l).is_some_and(|o| Rc::ptr_eq(o, i) || **o == **i))
    }
}

impl PathInfo {
    /// `emptyNormalPathInfo()`.
    pub fn empty_normal_path() -> PathInfo {
        PathInfo(smallvec::smallvec![(EdgeLabel::NormalPath, Rc::new(Info::default()))])
    }
    fn single(label: EdgeLabel, info: Rc<Info>) -> PathInfo {
        PathInfo(smallvec::smallvec![(label, info)])
    }
    pub fn get(&self, label: EdgeLabel) -> Option<&Rc<Info>> {
        self.0.iter().find(|(l, _)| *l == label).map(|(_, i)| i)
    }
    pub fn iter(&self) -> impl Iterator<Item = (EdgeLabel, &Info)> {
        self.0.iter().map(|(l, i)| (*l, &**i))
    }
    /// `transformingValues`.
    fn transform(&self, mut f: impl FnMut(&Info) -> Option<Info>) -> PathInfo {
        PathInfo(self.0.iter().map(|(l, i)| (*l, f(i).map_or_else(|| i.clone(), Rc::new))).collect())
    }

    /// `addRange`.
    pub fn add_range(&self, e: Event, range: RangeAtNode) -> PathInfo {
        if !range.range.can_be_visited() && !range.must_be_lateinit {
            return self.clone();
        }
        self.transform(|info| {
            let mut out = info.clone();
            match info.get(e) {
                None => out.put(e, range),
                Some(old) => {
                    let combined = if !range.range.can_be_visited() {
                        (old.range, old.location)
                    } else {
                        // The old location can be discarded: the sum is `ExactlyOnce` or
                        // `AtMostOnce` only if the old range is `Zero`.
                        (old.range.plus(range.range), range.location)
                    };
                    out.put(e, RangeAtNode::at(combined.0, combined.1, old.must_be_lateinit || range.must_be_lateinit));
                }
            }
            Some(out)
        })
    }

    /// `addRangeIfEmpty`.
    pub fn add_range_if_empty(&self, e: Event, range: RangeAtNode) -> PathInfo {
        if !range.range.can_be_visited() && !range.must_be_lateinit {
            return self.clone();
        }
        self.transform(|info| {
            if info.get(e).is_some() {
                return None;
            }
            let mut out = info.clone();
            out.put(e, range);
            Some(out)
        })
    }

    /// `overwriteRange`.
    pub fn overwrite_range(&self, e: Event, range: RangeAtNode) -> PathInfo {
        self.transform(|info| {
            if info.get(e) == Some(&range) {
                return None;
            }
            let mut out = info.clone();
            out.put(e, range);
            Some(out)
        })
    }

    /// `removeRange`.
    pub fn remove_range(&self, e: Event) -> PathInfo {
        self.transform(|info| {
            info.get(e)?;
            let mut out = info.clone();
            out.remove(e);
            Some(out)
        })
    }
}

/// `EventCollectingControlFlowGraphVisitor.mergeInfo`.
fn merge_info(cfg: &Cfg, a: &Rc<Info>, b: &Rc<Info>, node: NodeId) -> Rc<Info> {
    if Rc::ptr_eq(a, b) {
        // Equal ranges with a location merge to themselves, equal ranges without one do not
        // (`AtLeastOnce` joined with itself in a union node is `MoreThanOnce`).
        if a.iter().all(|(_, r)| r.location.is_some() || r.range == EventOccurrencesRange::Zero) {
            return a.clone();
        }
    }
    let is_union = cfg.is_union(node);
    if is_union && a.is_empty() {
        return b.clone();
    }
    let zero = RangeAtNode { range: EventOccurrencesRange::Zero, location: None, must_be_lateinit: false };
    let mut out = (**a).clone();
    // For union nodes keys absent from the other branch are unchanged; for other nodes their
    // lower bound becomes 0.
    let mut keys: Vec<Event> = b.iter().map(|(k, _)| k).collect();
    if !is_union {
        keys.extend(a.iter().map(|(k, _)| k).filter(|k| b.get(*k).is_none()));
    }
    for e in keys {
        let (r1, r2) = (a.get(e).copied().unwrap_or(zero), b.get(e).copied().unwrap_or(zero));
        let (k1, k2) = ((r1.range, r1.location), (r2.range, r2.location));
        let must_be_lateinit = r1.must_be_lateinit || r2.must_be_lateinit;
        let new = if k1.1.is_some() && k1 == k2 {
            // The event happened before branching.
            RangeAtNode { range: k1.0, location: k1.1, must_be_lateinit }
        } else if is_union {
            if k1.0 == EventOccurrencesRange::Zero {
                RangeAtNode { range: k2.0, location: k2.1, must_be_lateinit }
            } else if k2.0 == EventOccurrencesRange::Zero {
                RangeAtNode { range: k1.0, location: k1.1, must_be_lateinit }
            } else {
                // The event happens more than once, in different locations.
                RangeAtNode::at(k1.0.plus(k2.0), None, must_be_lateinit)
            }
        } else {
            let location = if k1.0 == EventOccurrencesRange::Zero {
                k2.1
            } else if k2.0 == EventOccurrencesRange::Zero {
                k1.1
            } else {
                Some(k1.1.filter(|l| Some(*l) == k2.1).unwrap_or(node))
            };
            RangeAtNode::at(k1.0.or(k2.0), location, must_be_lateinit)
        };
        out.put(e, new);
    }
    Rc::new(out)
}

/// `PathAwareControlFlowGraphVisitor.mergeInfo` for path-aware info.
fn merge_path_info(cfg: &Cfg, a: PathInfo, b: &PathInfo, node: NodeId) -> PathInfo {
    let mut out = a;
    for (label, right) in &b.0 {
        match out.0.iter_mut().find(|(l, _)| l == label) {
            Some((_, left)) => *left = merge_info(cfg, left, right, node),
            None => out.0.push((*label, right.clone())),
        }
    }
    out
}

/// `PathAwareControlFlowGraphVisitor.visitEdge`.
pub(super) fn visit_edge(cfg: &Cfg, from: NodeId, to: NodeId, metadata: Edge, data: &PathInfo) -> PathInfo {
    let label = metadata.label;
    if let NodeKind::FinallyBlockExit { .. } = cfg.kind(from) {
        // A finally exit splits labeled flow: data for a label only goes along the edge with
        // that label, the rest along the uncaught exception path to the next finally block.
        return if label == EdgeLabel::UncaughtExceptionPath {
            let mut out = data.clone();
            for &other in &cfg.node(from).following_nodes {
                let other_label = cfg.edge_from(other, from).label;
                if other_label != EdgeLabel::UncaughtExceptionPath {
                    out.0.retain(|(l, _)| *l != other_label);
                }
            }
            out
        } else {
            match data.get(label) {
                Some(info) => PathInfo::single(EdgeLabel::NormalPath, info.clone()),
                None => PathInfo::default(),
            }
        };
    }
    match label {
        EdgeLabel::NormalPath | EdgeLabel::PostponedPath => data.clone(),
        // A labeled edge from a jump to a `finally` block forks flow.
        _ => {
            let mut values = data.0.iter().map(|(_, i)| i.clone());
            match values.next() {
                None => data.clone(),
                Some(first) => PathInfo::single(label, values.fold(first, |a, b| merge_info(cfg, &a, &b, to))),
            }
        }
    }
}

/// `CfgTraverseDirection.Forward.isUsedInCfg`.
fn is_used_in_cfg(cfg: &Cfg, next: NodeId, edge: Edge) -> bool {
    edge.kind.used_in_cfa() && (!edge.kind.is_dead() || cfg.is_dead(next))
}

/// `CFGNode.previousCfgNodes`.
pub(super) fn previous_cfg_nodes(cfg: &Cfg, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let dead = cfg.is_dead(node);
    cfg.node(node).previous_nodes.iter().copied().filter(move |p| {
        let kind = cfg.edge_from(node, *p).kind;
        kind.used_in_cfa() && (dead || !kind.is_dead())
    })
}

/// The visitor of [`traverse_to_fixed_point`] (`EventCollectingControlFlowGraphVisitor`).
pub(super) trait EventCollector {
    /// `visitSubGraph`: `false` to skip the subgraph.
    fn visit_sub_graph(&self, cfg: &Cfg, node: NodeId, graph: GraphId) -> bool;
    /// `visitEdge`.
    fn visit_edge(&self, cfg: &Cfg, from: NodeId, to: NodeId, metadata: Edge, data: &PathInfo) -> PathInfo;
    /// `node.accept(visitor, data)`.
    fn visit_node(&self, cfg: &Cfg, node: NodeId, data: PathInfo) -> PathInfo;
}

/// `ControlFlowGraph.traverseToFixedPoint`.
pub(super) fn traverse_to_fixed_point(cfg: &Cfg, graph: GraphId, visitor: &dyn EventCollector) -> FxHashMap<NodeId, PathInfo> {
    let mut node_map = FxHashMap::default();
    while traverse_once(cfg, graph, visitor, &mut node_map) {}
    node_map
}

fn traverse_once(cfg: &Cfg, graph: GraphId, visitor: &dyn EventCollector, node_map: &mut FxHashMap<NodeId, PathInfo>) -> bool {
    let mut changed = false;
    for &node in &cfg.graph(graph).nodes {
        let mut datum: Option<PathInfo> = None;
        for &previous in &cfg.node(node).previous_nodes {
            let edge = cfg.edge_from(node, previous);
            if !is_used_in_cfg(cfg, node, edge) {
                continue;
            }
            let Some(data) = node_map.get(&previous) else { continue };
            let data = visitor.visit_edge(cfg, previous, node, edge, data);
            datum = Some(match datum {
                Some(d) => merge_path_info(cfg, d, &data, node),
                None => data,
            });
        }
        let new = visitor.visit_node(cfg, node, datum.unwrap_or_else(PathInfo::empty_normal_path));
        if node_map.get(&node) != Some(&new) {
            changed = true;
        }
        node_map.insert(node, new);
        for sub in cfg.sub_graphs(node) {
            if visitor.visit_sub_graph(cfg, node, sub) && traverse_once(cfg, sub, visitor, node_map) {
                changed = true;
            }
        }
    }
    changed
}
