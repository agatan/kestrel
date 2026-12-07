package body

// Port of crates/kestrel_resolve/src/body/cfa/info.rs, itself a port of
// compiler/fir/checkers/checkers.api/src/org/jetbrains/kotlin/fir/analysis/cfa/util/
// {PathAwareControlFlowGraphVisitor,EventCollectingControlFlowGraphVisitor,CfgTraverser}.kt and
// MarkedEventOccurrencesRange of core/compiler.common/src/org/jetbrains/kotlin/contracts/
// description/EventOccurrencesRange.kt of kotlinc 2.4.21 (Kotlin project, Apache License 2.0).
// The visitor is the interface eventCollector (only the forward direction is used); events are
// indices of the tracked variables and the persistent maps are small sorted slices shared by
// pointer between the nodes that do not change them.

import (
	"fmt"
	"sort"

	"github.com/agatan/kestrel/internal/resolve/contract"
	"github.com/agatan/kestrel/internal/resolve/dfa"
)

// noLocation is the location of an event that may happen more than once.
const noLocation = ^dfa.NodeId(0)

// rangeAtNode is EventOccurrencesRangeAtNode with its MarkedEventOccurrencesRange: events that
// happen at most once carry their location.
type rangeAtNode struct {
	rng contract.EventOccurrencesRange
	// location is MarkedEventOccurrencesRange.location (AtMostOnce and ExactlyOnce only;
	// noLocation otherwise).
	location dfa.NodeId
	// mustBeLateinit: the variable, though initialized, was read before it was written.
	mustBeLateinit bool
}

// rangeAt is EventOccurrencesRange.at(marker).
func rangeAt(r contract.EventOccurrencesRange, marker dfa.NodeId, mustBeLateinit bool) rangeAtNode {
	location := noLocation
	if r == contract.AtMostOnce || r == contract.ExactlyOnce {
		if marker == noLocation {
			panic(fmt.Sprintf("body: an event that happens at most once (%v) requires a location", r))
		}
		location = marker
	}
	return rangeAtNode{rng: r, location: location, mustBeLateinit: mustBeLateinit}
}

func exactlyOnceAt(node dfa.NodeId) rangeAtNode {
	return rangeAtNode{rng: contract.ExactlyOnce, location: node}
}

var zeroRange = rangeAtNode{rng: contract.Zero, location: noLocation}

// event is the index of a tracked variable.
type event = uint32

type eventRange struct {
	e event
	r rangeAtNode
}

// eventInfo is EventOccurrencesRangeInfo, sorted by event. Values are never mutated once shared.
type eventInfo []eventRange

func (i eventInfo) find(e event) int {
	return sort.Search(len(i), func(k int) bool { return i[k].e >= e })
}

func (i eventInfo) get(e event) (rangeAtNode, bool) {
	if k := i.find(e); k < len(i) && i[k].e == e {
		return i[k].r, true
	}
	return rangeAtNode{}, false
}

// put returns a copy of i with e set to r.
func (i eventInfo) put(e event, r rangeAtNode) eventInfo {
	k := i.find(e)
	if k < len(i) && i[k].e == e {
		out := append(eventInfo(nil), i...)
		out[k].r = r
		return out
	}
	out := make(eventInfo, 0, len(i)+1)
	out = append(out, i[:k]...)
	out = append(out, eventRange{e, r})
	return append(out, i[k:]...)
}

// remove returns a copy of i without e.
func (i eventInfo) remove(e event) eventInfo {
	k := i.find(e)
	if k >= len(i) || i[k].e != e {
		return i
	}
	out := make(eventInfo, 0, len(i)-1)
	out = append(out, i[:k]...)
	return append(out, i[k+1:]...)
}

func (i eventInfo) equal(o eventInfo) bool {
	if len(i) != len(o) {
		return false
	}
	for k := range i {
		if i[k] != o[k] {
			return false
		}
	}
	return true
}

func sameInfo(a, b *eventInfo) bool { return a == b || a.equal(*b) }

type labeledInfo struct {
	label dfa.EdgeLabel
	info  *eventInfo
}

// pathInfo is PathAwareControlFlowInfo: the info per label a node is reached with. A completely
// empty value is not the same as empty info on the normal path. Values are never mutated once
// shared.
type pathInfo []labeledInfo

var normalLabel = dfa.EdgeLabel{Kind: dfa.NormalPath}

// emptyNormalPathInfo is emptyNormalPathInfo().
func emptyNormalPathInfo() pathInfo { return pathInfo{{normalLabel, &eventInfo{}}} }

func (p pathInfo) get(label dfa.EdgeLabel) *eventInfo {
	for _, l := range p {
		if l.label == label {
			return l.info
		}
	}
	return nil
}

func (p pathInfo) equal(o pathInfo) bool {
	if len(p) != len(o) {
		return false
	}
	for _, l := range p {
		other := o.get(l.label)
		if other == nil || !sameInfo(l.info, other) {
			return false
		}
	}
	return true
}

// transform is transformingValues: f returns nil to keep a value.
func (p pathInfo) transform(f func(eventInfo) *eventInfo) pathInfo {
	out := make(pathInfo, len(p))
	for k, l := range p {
		out[k] = l
		if n := f(*l.info); n != nil {
			out[k].info = n
		}
	}
	return out
}

// addRange is addRange.
func (p pathInfo) addRange(e event, r rangeAtNode) pathInfo {
	if !r.rng.CanBeVisited() && !r.mustBeLateinit {
		return p
	}
	return p.transform(func(info eventInfo) *eventInfo {
		old, ok := info.get(e)
		var out eventInfo
		if !ok {
			out = info.put(e, r)
		} else {
			rng, location := old.rng, old.location
			if r.rng.CanBeVisited() {
				// The old location can be discarded: the sum is ExactlyOnce or AtMostOnce only
				// if the old range is Zero.
				rng, location = old.rng.Plus(r.rng), r.location
			}
			out = info.put(e, rangeAt(rng, location, old.mustBeLateinit || r.mustBeLateinit))
		}
		return &out
	})
}

// addRangeIfEmpty is addRangeIfEmpty.
func (p pathInfo) addRangeIfEmpty(e event, r rangeAtNode) pathInfo {
	if !r.rng.CanBeVisited() && !r.mustBeLateinit {
		return p
	}
	return p.transform(func(info eventInfo) *eventInfo {
		if _, ok := info.get(e); ok {
			return nil
		}
		out := info.put(e, r)
		return &out
	})
}

// overwriteRange is overwriteRange.
func (p pathInfo) overwriteRange(e event, r rangeAtNode) pathInfo {
	return p.transform(func(info eventInfo) *eventInfo {
		if old, ok := info.get(e); ok && old == r {
			return nil
		}
		out := info.put(e, r)
		return &out
	})
}

// removeRange is removeRange.
func (p pathInfo) removeRange(e event) pathInfo {
	return p.transform(func(info eventInfo) *eventInfo {
		if _, ok := info.get(e); !ok {
			return nil
		}
		out := info.remove(e)
		return &out
	})
}

// mergeInfo is EventCollectingControlFlowGraphVisitor.mergeInfo.
func mergeInfo(cfg *dfa.Cfg, a, b *eventInfo, node dfa.NodeId) *eventInfo {
	if a == b {
		// Equal ranges with a location merge to themselves, equal ranges without one do not
		// (AtLeastOnce joined with itself in a union node is MoreThanOnce).
		self := true
		for _, x := range *a {
			if x.r.location == noLocation && x.r.rng != contract.Zero {
				self = false
				break
			}
		}
		if self {
			return a
		}
	}
	isUnion := cfg.IsUnion(node)
	if isUnion && len(*a) == 0 {
		return b
	}
	out := *a
	// For union nodes keys absent from the other branch are unchanged; for other nodes their
	// lower bound becomes 0.
	keys := make([]event, 0, len(*b))
	for _, x := range *b {
		keys = append(keys, x.e)
	}
	if !isUnion {
		for _, x := range *a {
			if _, ok := b.get(x.e); !ok {
				keys = append(keys, x.e)
			}
		}
	}
	for _, e := range keys {
		r1, ok := a.get(e)
		if !ok {
			r1 = zeroRange
		}
		r2, ok := b.get(e)
		if !ok {
			r2 = zeroRange
		}
		mustBeLateinit := r1.mustBeLateinit || r2.mustBeLateinit
		var n rangeAtNode
		switch {
		case r1.location != noLocation && r1.rng == r2.rng && r1.location == r2.location:
			// The event happened before branching.
			n = rangeAtNode{rng: r1.rng, location: r1.location, mustBeLateinit: mustBeLateinit}
		case isUnion:
			switch {
			case r1.rng == contract.Zero:
				n = rangeAtNode{rng: r2.rng, location: r2.location, mustBeLateinit: mustBeLateinit}
			case r2.rng == contract.Zero:
				n = rangeAtNode{rng: r1.rng, location: r1.location, mustBeLateinit: mustBeLateinit}
			default:
				// The event happens more than once, in different locations.
				n = rangeAt(r1.rng.Plus(r2.rng), noLocation, mustBeLateinit)
			}
		default:
			var location dfa.NodeId
			switch {
			case r1.rng == contract.Zero:
				location = r2.location
			case r2.rng == contract.Zero:
				location = r1.location
			case r1.location != noLocation && r1.location == r2.location:
				location = r1.location
			default:
				location = node
			}
			n = rangeAt(r1.rng.Or(r2.rng), location, mustBeLateinit)
		}
		out = out.put(e, n)
	}
	return &out
}

// mergePathInfo is PathAwareControlFlowGraphVisitor.mergeInfo for path-aware info.
func mergePathInfo(cfg *dfa.Cfg, a, b pathInfo, node dfa.NodeId) pathInfo {
	out := append(pathInfo(nil), a...)
	for _, r := range b {
		found := false
		for k := range out {
			if out[k].label == r.label {
				out[k].info = mergeInfo(cfg, out[k].info, r.info, node)
				found = true
				break
			}
		}
		if !found {
			out = append(out, r)
		}
	}
	return out
}

// pathAwareVisitEdge is PathAwareControlFlowGraphVisitor.visitEdge.
func pathAwareVisitEdge(cfg *dfa.Cfg, from, to dfa.NodeId, metadata dfa.Edge, data pathInfo) pathInfo {
	label := metadata.Label
	if cfg.Kind(from).Kind == dfa.NFinallyBlockExit {
		// A finally exit splits labeled flow: data for a label only goes along the edge with that
		// label, the rest along the uncaught exception path to the next finally block.
		if label.Kind == dfa.UncaughtExceptionPath {
			out := append(pathInfo(nil), data...)
			for _, other := range cfg.N(from).FollowingNodes {
				otherLabel := cfg.EdgeFrom(other, from).Label
				if otherLabel.Kind != dfa.UncaughtExceptionPath {
					kept := out[:0:0]
					for _, l := range out {
						if l.label != otherLabel {
							kept = append(kept, l)
						}
					}
					out = kept
				}
			}
			return out
		}
		if info := data.get(label); info != nil {
			return pathInfo{{normalLabel, info}}
		}
		return pathInfo{}
	}
	switch label.Kind {
	case dfa.NormalPath, dfa.PostponedPath:
		return data
	}
	// A labeled edge from a jump to a `finally` block forks flow.
	if len(data) == 0 {
		return data
	}
	merged := data[0].info
	for _, l := range data[1:] {
		merged = mergeInfo(cfg, merged, l.info, to)
	}
	return pathInfo{{label, merged}}
}

// isUsedInCfg is CfgTraverseDirection.Forward.isUsedInCfg.
func isUsedInCfg(cfg *dfa.Cfg, next dfa.NodeId, edge dfa.Edge) bool {
	return edge.Kind.UsedInCfa() && (!edge.Kind.IsDead() || cfg.IsDead(next))
}

// previousCfgNodes is CFGNode.previousCfgNodes.
func previousCfgNodes(cfg *dfa.Cfg, node dfa.NodeId) []dfa.NodeId {
	dead := cfg.IsDead(node)
	var out []dfa.NodeId
	for _, p := range cfg.N(node).PreviousNodes {
		kind := cfg.EdgeFrom(node, p).Kind
		if kind.UsedInCfa() && (dead || !kind.IsDead()) {
			out = append(out, p)
		}
	}
	return out
}

// eventCollector is the visitor of traverseToFixedPoint (EventCollectingControlFlowGraphVisitor).
type eventCollector interface {
	// visitSubGraph: false to skip the subgraph.
	visitSubGraph(cfg *dfa.Cfg, node dfa.NodeId, graph dfa.GraphId) bool
	visitEdge(cfg *dfa.Cfg, from, to dfa.NodeId, metadata dfa.Edge, data pathInfo) pathInfo
	// visitNode is node.accept(visitor, data).
	visitNode(cfg *dfa.Cfg, node dfa.NodeId, data pathInfo) pathInfo
}

// traverseToFixedPoint is ControlFlowGraph.traverseToFixedPoint.
func traverseToFixedPoint(cfg *dfa.Cfg, graph dfa.GraphId, visitor eventCollector) map[dfa.NodeId]pathInfo {
	nodeMap := map[dfa.NodeId]pathInfo{}
	for traverseOnce(cfg, graph, visitor, nodeMap) {
	}
	return nodeMap
}

func traverseOnce(cfg *dfa.Cfg, graph dfa.GraphId, visitor eventCollector, nodeMap map[dfa.NodeId]pathInfo) bool {
	changed := false
	for _, node := range cfg.Graph(graph).Nodes {
		var datum pathInfo
		hasDatum := false
		for _, previous := range cfg.N(node).PreviousNodes {
			edge := cfg.EdgeFrom(node, previous)
			if !isUsedInCfg(cfg, node, edge) {
				continue
			}
			data, ok := nodeMap[previous]
			if !ok {
				continue
			}
			data = visitor.visitEdge(cfg, previous, node, edge, data)
			if hasDatum {
				datum = mergePathInfo(cfg, datum, data, node)
			} else {
				datum, hasDatum = data, true
			}
		}
		if !hasDatum {
			datum = emptyNormalPathInfo()
		}
		n := visitor.visitNode(cfg, node, datum)
		if old, ok := nodeMap[node]; !ok || !old.equal(n) {
			changed = true
		}
		nodeMap[node] = n
		for _, sub := range cfg.SubGraphs(node) {
			if visitor.visitSubGraph(cfg, node, sub) && traverseOnce(cfg, sub, visitor, nodeMap) {
				changed = true
			}
		}
	}
	return changed
}
