package calls

// Tower resolution: a port of FirTowerResolver.kt, FirTowerResolveTask.kt,
// TowerResolveManager.kt and FirInvokeResolveTowerExtension.kt via
// crates/kestrel_resolve/src/calls/tower/mod.rs.
//
// Tasks without coroutines: upstream resolver tasks are coroutines that suspend in requestGroup
// before every tower level until their group is the smallest one queued (TowerResolveManager).
// Here a task is a queue of steps (one per processLevel call) generated from the same
// enumeration code; a step is executed when the task is resumed, and the manager reproduces
// requestGroup: a task is abandoned when shouldStopAtTheLevel(group), and re-queued with the
// step's group when some queued task has a group <= it. Decisions taken by upstream tasks
// between levels (emptyScopes, implicitReceiverValuesWithEmptyScopes) are evaluated when the step
// runs, so the observable order is the same. The queue is a port of java.util.PriorityQueue's
// binary heap so that ties are broken identically.

import (
	"fmt"
	"slices"
	"sync"

	"github.com/agatan/kestrel/internal/perfcount"
	"github.com/agatan/kestrel/internal/resolve/inference"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/resolve/resolver"
	"github.com/agatan/kestrel/internal/resolve/towerdata"
	"github.com/agatan/kestrel/internal/sema"
)

// towerContext is the mutable state shared by the tasks of one resolution.
type towerContext struct {
	h                   Host
	implicitQualifiers  []implicitQualifier
	containingClassList []sema.ClassSymbol
	containingSet       bool
	// freeCollector is the reusable callable collector of scope levels (nil while taken).
	freeCollector *callableCollector
	// freeClassifiers is the reusable classifier collector of constructor lookups (nil while
	// taken).
	freeClassifiers *classifierCollector
}

type implicitQualifier struct {
	class sema.ClassSymbol
	expr  ExprRef
}

// implicitQualifier is toImplicitResolvedQualifierReceiver(...) of a class (cached per
// resolution).
func (t *towerContext) implicitQualifier(c sema.ClassSymbol) ExprRef {
	for _, q := range t.implicitQualifiers {
		if q.class == c {
			return q.expr
		}
	}
	q := buildResolvedQualifierForClass(t.h, c, sema.SourceNone, 0, false, nil)
	// markNotUsedAsExpressionIf(definitelyNotCompanion && resolvedToCompanionObject): the implicit
	// receiver of a static member names the class, never its companion object.
	if q.ResolvedToCompanionObject {
		q.ResolvedToCompanionObject = false
		q.AccessedObjectSymbol = 0
	}
	e := t.h.BuildResolvedQualifier(q)
	t.implicitQualifiers = append(t.implicitQualifiers, implicitQualifier{c, e})
	return e
}

func (t *towerContext) containingClasses() []sema.ClassSymbol {
	if !t.containingSet {
		t.containingSet = true
		for _, d := range t.h.ContainingDeclarations() {
			if d.Class != 0 {
				t.containingClassList = append(t.containingClassList, d.Class)
			}
		}
	}
	return t.containingClassList
}

// ----------------------------------------------------------------------------- tower data

type localScopeAt struct {
	index int
	scope towerdata.Scope
}

// towerDataElementsForName is TowerDataElementsForName.
type towerDataElementsForName struct {
	// nonLocalInnerFirst are nonLocalTowerDataElements, innermost first (index: depth).
	nonLocalInnerFirst []*towerdata.Element
	// locals are reversedFilteredLocalScopes as (index, scope).
	locals []localScopeAt
}

// fill sets n to the elements of c for name, reusing n's storage.
func (n *towerDataElementsForName) fill(name sema.Name, c *towerdata.Context) {
	n.nonLocalInnerFirst, n.locals = n.nonLocalInnerFirst[:0], n.locals[:0]
	for e := range c.NonLocalInnerFirst() {
		n.nonLocalInnerFirst = append(n.nonLocalInnerFirst, e)
	}
	depth := 0
	for l := range c.LocalScopesInnerFirst() {
		if l.MayContainName(name) {
			n.locals = append(n.locals, localScopeAt{depth, towerdata.Scope{Kind: towerdata.LocalScopeKind, Local: l}})
		}
		depth++
	}
}

// nonLocal is nonLocalTowerDataElements.asReversed()[depth].
func (n *towerDataElementsForName) nonLocal(depth int) *towerdata.Element {
	return n.nonLocalInnerFirst[depth]
}

func (n *towerDataElementsForName) scope(s *levelScope) *towerdata.Scope {
	switch s.Kind {
	case levelScopeLocal:
		return &n.locals[s.Index].scope
	case levelScopeNonLocal:
		e := n.nonLocal(int(s.Index))
		if e.Scope.Kind == 0 {
			panic("calls: level of a non-local element without scope")
		}
		return &e.Scope
	}
	return s.Own
}

type depthReceiver struct {
	depth    int
	receiver *towerdata.ImplicitValue
}

// implicitReceivers are implicitReceivers with their depth.
func (n *towerDataElementsForName) implicitReceivers() []depthReceiver {
	var out []depthReceiver
	for d := range len(n.nonLocalInnerFirst) {
		if r := n.nonLocal(d).ImplicitReceiver; r != nil {
			out = append(out, depthReceiver{d, r})
		}
	}
	return out
}

// ----------------------------------------------------------------------------- steps

// scopeKey is the identity of a scope across enumerations (emptyScopes).
type scopeKey struct {
	nonLocal bool
	index    uint32
}

type onEmptyKind uint8

const (
	onEmptyNothing onEmptyKind = iota
	onEmptyAddEmptyScope
	onEmptyAddEmptyImplicitReceiver
)

type guardKind uint8

const (
	guardAlways guardKind = iota
	// guardVariableAccessOrScopeNotEmpty: info.callKind == VariableAccess || scope !in emptyScopes.
	guardVariableAccessOrScopeNotEmpty
	guardScopeNotEmpty
	guardImplicitReceiverNotEmpty
)

type stepKind uint8

const (
	stepLevel stepKind = iota
	// stepImplicitReceiverBlock is processCandidatesWithGivenImplicitReceiverAsValue (expanded when
	// reached).
	stepImplicitReceiverBlock
	// stepImplicitReceiverRest: the remaining levels of an implicit receiver block from position
	// next (value: the receiver as a value), generated one at a time like stepNoReceiverRest.
	stepImplicitReceiverRest
	// stepNoReceiverRest: the remaining steps of runResolverForNoReceiver from position next of its
	// enumeration (generated one at a time: most calls stop at an early level).
	stepNoReceiverRest
	// stepExpressionReceiverRest: the remaining steps of runResolverForExpressionReceiver from
	// position next (receiver: level.DispatchReceiver; group: the parent group).
	stepExpressionReceiverRest
)

type step struct {
	kind  stepKind
	group TowerGroup
	level towerLevel
	info  *CallInfo
	// receiverAsArgument: info.withReceiverAsArgument(implicitReceiverValue.receiverExpression).
	receiverAsArgument   *towerdata.ImplicitValue
	explicitReceiverKind ExplicitReceiverKind
	onEmpty              onEmptyKind
	onEmptyScope         scopeKey
	onEmptyDepth         uint32
	guard                guardKind
	guardScope           scopeKey
	guardDepth           uint32
	// stepImplicitReceiverBlock and stepImplicitReceiverRest.
	receiver *towerdata.ImplicitValue
	value    *receiverValue
	depth    int
	// stepNoReceiverRest.
	next           int
	skipSynthetics bool
}

// invokeReceiverMode is OnSuccessfulLevel of InvokeReceiverResolveTask (nil: nothing).
type invokeReceiverMode struct {
	builtinExtensionMode bool
	originalInfo         *CallInfo
}

type towerTask struct {
	collector *CandidateCollector
	factory   *CandidateFactory
	// interceptInvokeReceiver is interceptTowerGroup of InvokeReceiverResolveTask.
	interceptInvokeReceiver bool
	// predictedEmpty: invokeReceiverMayExist said this invoke receiver task finds nothing
	// (made only with KESTREL_VERIFY_TOWER_FUSION, to check it).
	predictedEmpty    bool
	onSuccessfulLevel *invokeReceiverMode
	steps             []step
	// inLevel: a level step of the task runs from its slot (no step may be pushed).
	inLevel bool
	// used is the most steps the stack held (popped slots are cleared on release).
	used    int
	running bool
	names   *towerDataElementsForName
	// namesBuf backs names (tasks are pooled with their buffers, see release).
	namesBuf               towerDataElementsForName
	emptyScopes            []scopeKey
	emptyImplicitReceivers []uint32
	// emptyScopesBuf and emptyReceiversBuf back the two lists while they are short.
	emptyScopesBuf    [4]scopeKey
	emptyReceiversBuf [4]uint32
	// started: the task ran before (it is queued again right before a level whose requestGroup
	// already happened); a fresh task requests the group of its first level like any other.
	started bool
}

// push appends a step (while the task is built, before it runs).
func (t *towerTask) push(s step) {
	if t.running {
		panic("calls: step appended to a running task")
	}
	t.steps = append(t.steps, s)
	t.used = max(t.used, len(t.steps))
}

// pushNext puts a step in front of the remaining ones of a running task.
func (t *towerTask) pushNext(s step) {
	if t.inLevel {
		panic("calls: step pushed while a level of the task runs")
	}
	t.steps = append(t.steps, s)
	t.used = max(t.used, len(t.steps))
}

// The steps of a running task are a stack (the next step last), so that taking the next step
// and putting steps in front of the remaining ones do not move them.

func (t *towerTask) start() {
	if !t.running {
		t.running = true
		slices.Reverse(t.steps)
	}
}

// top is the next step, changed in place by the steps that continue with a successor (its
// address is valid until the next push).
func (t *towerTask) top() (*step, bool) {
	t.start()
	n := len(t.steps)
	if n == 0 {
		return nil, false
	}
	return &t.steps[n-1], true
}

// drop removes the next step.
func (t *towerTask) drop() { t.steps = t.steps[:len(t.steps)-1] }

// ----------------------------------------------------------------------------- manager

type queuedTask struct {
	group TowerGroup
	task  *towerTask
}

// taskQueue is java.util.PriorityQueue<SuspendedResolverTask> (binary heap ordered by group).
type taskQueue struct{ heap []queuedTask }

func (q *taskQueue) push(g TowerGroup, t *towerTask) {
	q.heap = append(q.heap, queuedTask{g, t})
	k := len(q.heap) - 1
	for k > 0 {
		parent := (k - 1) >> 1
		if q.heap[k].group.Compare(q.heap[parent].group) >= 0 {
			break
		}
		q.heap[k], q.heap[parent] = q.heap[parent], q.heap[k]
		k = parent
	}
}

func (q *taskQueue) peekGroup() (TowerGroup, bool) {
	if len(q.heap) == 0 {
		return TowerGroup{}, false
	}
	return q.heap[0].group, true
}

func (q *taskQueue) poll() (queuedTask, bool) {
	if len(q.heap) == 0 {
		return queuedTask{}, false
	}
	last := len(q.heap) - 1
	q.heap[0], q.heap[last] = q.heap[last], q.heap[0]
	result := q.heap[last]
	q.heap = q.heap[:last]
	// siftDown(0, x)
	n := len(q.heap)
	k, half := 0, n>>1
	for k < half {
		child := 2*k + 1
		if right := child + 1; right < n && q.heap[child].group.Compare(q.heap[right].group) > 0 {
			child = right
		}
		if q.heap[k].group.Compare(q.heap[child].group) <= 0 {
			break
		}
		q.heap[k], q.heap[child] = q.heap[child], q.heap[k]
		k = child
	}
	return result, true
}

// towerResolver is TowerResolveManager + FirTowerResolver state of one resolution.
type towerResolver struct {
	ctx *towerContext
	// ownCtx backs ctx (pooled with the resolver).
	ownCtx towerContext
	// collector is the main collector (shouldStopAtTheLevel of the manager).
	collector *CandidateCollector
	queue     taskQueue
	// tasks are the tasks of this resolution: they go back to taskPool with their step stacks
	// when it ends (call resolution builds them for every call: allocating them anew was a
	// fifth of the bytes a `kestrel check` allocates).
	tasks []*towerTask
}

// release returns the step stacks of the resolution's tasks (cleared: steps hold pointers).
func (r *towerResolver) release() {
	r.ctx.releaseCollectors()
	for _, t := range r.tasks {
		// Cleared (steps and scopes hold pointers) and kept with its buffers for the next
		// resolution: nothing outside the resolution refers to a task.
		steps := t.steps[:cap(t.steps)]
		clear(steps[:t.used])
		locals := t.namesBuf.locals[:cap(t.namesBuf.locals)]
		clear(locals[:len(t.namesBuf.locals)])
		nonLocal := t.namesBuf.nonLocalInnerFirst[:cap(t.namesBuf.nonLocalInnerFirst)]
		clear(nonLocal[:len(t.namesBuf.nonLocalInnerFirst)])
		*t = towerTask{steps: steps[:0], namesBuf: towerDataElementsForName{nonLocalInnerFirst: nonLocal[:0], locals: locals[:0]}}
		taskPool.Put(t)
	}
	clear(r.tasks)
	r.tasks = r.tasks[:0]
}

// resolvers are released tower resolvers with their contexts and buffers (a resolution runs
// for every call; nested resolutions take their own).
var resolvers = sync.Pool{New: func() any {
	r := &towerResolver{}
	r.ctx = &r.ownCtx
	return r
}}

func takeResolver(h Host, collector *CandidateCollector) *towerResolver {
	r := resolvers.Get().(*towerResolver)
	r.ctx.h, r.collector = h, collector
	return r
}

// putResolver returns a released resolver: nothing outside the resolution refers to it.
func putResolver(r *towerResolver) {
	heap := r.queue.heap[:cap(r.queue.heap)]
	clear(heap)
	tasks := r.tasks[:0]
	quals := r.ctx.implicitQualifiers[:cap(r.ctx.implicitQualifiers)]
	clear(quals)
	classes := r.ctx.containingClassList[:0]
	classifiers := r.ctx.freeClassifiers
	r.ownCtx = towerContext{implicitQualifiers: quals[:0], containingClassList: classes, freeClassifiers: classifiers}
	r.collector, r.queue = nil, taskQueue{heap: heap[:0]}
	r.tasks = tasks
	resolvers.Put(r)
}

// taskPool are released tower tasks with their step stacks and name buffers.
var taskPool = sync.Pool{New: func() any { return new(towerTask) }}

func (r *towerResolver) shouldStopAt(g TowerGroup) bool { return r.collector.ShouldStopAtTheGroup(g) }

func (r *towerResolver) enqueue(t *towerTask) { r.queue.push(StartTowerGroup(), t) }

// runTasks is runTasks().
func (r *towerResolver) runTasks() {
	for {
		q, ok := r.queue.poll()
		if !ok {
			return
		}
		if r.shouldStopAt(q.group) {
			continue
		}
		resumed := q.task.started
		q.task.started = true
		if q.task.interceptInvokeReceiver {
			if start, ok := invokeTime.Start(); ok {
				r.resume(q.task, resumed)
				invokeTime.Stop(start)
				continue
			}
		}
		r.resume(q.task, resumed)
	}
}

// resume runs task until it suspends, stops or finishes. resumed: the task was suspended right
// before its first step (whose requestGroup already happened).
func (r *towerResolver) resume(t *towerTask, resumed bool) {
	for {
		// The "rest" steps produce their next level step and stay below it with an advanced
		// cursor: they are changed in place (a step is large, copying it in and out of the
		// stack showed in profiles).
		top, ok := t.top()
		if !ok {
			return
		}
		switch top.kind {
		case stepNoReceiverRest:
			if next, after, ok := noReceiverStep(t.names, top.next, top.info, top.skipSynthetics); ok {
				top.next = after
				t.pushNext(next)
			} else {
				t.drop()
			}
			continue
		case stepExpressionReceiverRest:
			if next, after, ok := expressionReceiverStep(r.ctx.h, t.names, top.next, top.info, top.level.DispatchReceiver, top.group); ok {
				top.next = after
				t.pushNext(next)
			} else {
				t.drop()
			}
			continue
		case stepImplicitReceiverBlock:
			top.kind, top.value, top.next = stepImplicitReceiverRest, implicitReceiver(top.receiver), 0
			continue
		case stepImplicitReceiverRest:
			if next, after, ok := implicitReceiverBlockStep(r.ctx.h, t.names, top); ok {
				top.next = after
				t.pushNext(next)
			} else {
				t.drop()
			}
			continue
		}
		if top.kind != stepLevel {
			panic("calls: unknown tower step")
		}
		pass := true
		switch top.guard {
		case guardVariableAccessOrScopeNotEmpty:
			pass = top.info.CallKind == KindVariableAccess || !slices.Contains(t.emptyScopes, top.guardScope)
		case guardScopeNotEmpty:
			pass = !slices.Contains(t.emptyScopes, top.guardScope)
		case guardImplicitReceiverNotEmpty:
			pass = !slices.Contains(t.emptyImplicitReceivers, top.guardDepth)
		}
		if !pass {
			t.drop()
			continue
		}
		final := top.group
		if t.interceptInvokeReceiver {
			final = top.group.WithInvokeResolvePriority(InvokePriorityInvokeReceiver)
		}
		if !resumed {
			// requestGroup(finalGroup).
			if r.shouldStopAt(final) {
				t.drop()
				return
			}
			if p, ok := r.queue.peekGroup(); ok && p.Compare(final) <= 0 {
				// Suspended before this level: it stays next.
				top.guard = guardAlways
				r.queue.push(final, t)
				return
			}
		}
		// The level runs from its slot (processLevel queues other tasks, never steps of t), then
		// leaves the stack.
		resumed = false
		t.inLevel = true
		empty := r.processLevel(t, top, final)
		t.inLevel = false
		if empty {
			switch top.onEmpty {
			case onEmptyAddEmptyScope:
				t.emptyScopes = append(t.emptyScopes, top.onEmptyScope)
			case onEmptyAddEmptyImplicitReceiver:
				t.emptyImplicitReceivers = append(t.emptyImplicitReceivers, top.onEmptyDepth)
			}
		}
		t.drop()
	}
}

// processLevel is FirBaseTowerResolveTask.processLevel: returns whether the level was empty.
func (r *towerResolver) processLevel(t *towerTask, s *step, group TowerGroup) bool {
	h := r.ctx.h
	info := s.info
	if s.receiverAsArgument != nil {
		e := h.ImplicitReceiverExpression(s.receiverAsArgument)
		info = info.WithReceiverAsArgument(h, PositionalArgument(e, h.ExprSource(e)))
	}
	collector, factory := t.collector, t.factory
	kind := s.explicitReceiverKind
	consumer := func(c levelCandidate) inference.CandidateApplicability {
		if c.Symbol.Kind == SymbolCallable {
			h.PrepareReturnType(c.Symbol.Callable)
		}
		candidate := factory.CreateCandidate(h, info, c.Symbol, kind, c.Scope, c.DispatchReceiver, c.GivenExtensionReceiver, c.ObjectsByName, c.IsFromOriginalTypeInPresenceOfSmartCast)
		a := ProcessCandidate(h, candidate, true, false)
		return collector.ConsumeProcessedCandidate(group, candidate, a)
	}
	result := s.level.handle(t.names, r.ctx, info, collector.ShouldStopResolve, consumer)
	if collector.IsSuccess() {
		r.onSuccessfulLevel(t, group)
	}
	return result == resultScopeEmpty
}

func (r *towerResolver) onSuccessfulLevel(t *towerTask, group TowerGroup) {
	m := t.onSuccessfulLevel
	if m == nil {
		return
	}
	candidates := append([]*Candidate(nil), t.collector.BestCandidates()...)
	r.enqueueResolverTasksForInvokeReceiverCandidates(m.builtinExtensionMode, m.originalInfo, group, candidates)
	for _, d := range t.collector.ForwardedDiagnostics {
		r.collector.AddForwardedDiagnostic(d)
	}
	t.collector.ForwardedDiagnostics = nil
	t.collector.NewDataSet()
}

// ------------------------------------------------------------------ task builders

func (r *towerResolver) newTask(collector *CandidateCollector, factory *CandidateFactory, name sema.Name) *towerTask {
	t := taskPool.Get().(*towerTask)
	t.collector, t.factory = collector, factory
	t.namesBuf.fill(name, r.ctx.h.TowerDataContext())
	t.names = &t.namesBuf
	t.emptyScopes, t.emptyImplicitReceivers = t.emptyScopesBuf[:0], t.emptyReceiversBuf[:0]
	r.tasks = append(r.tasks, t)
	return t
}

// enqueueResolutionTasks is enqueueResolutionTasks.
func (r *towerResolver) enqueueResolutionTasks(info *CallInfo, factory *CandidateFactory) {
	h := r.ctx.h
	main := r.newTask(r.collector, factory, info.Name)
	er := info.ExplicitReceiver
	switch {
	case er == nil:
		runResolverForNoReceiver(main, info, false)
		r.enqueue(main)
		r.enqueueResolveTasksForNoReceiver(info, main.names)
	case er.IsStub:
		runResolverForExpressionReceiver(h, main, info, *er, EmptyRootGroup)
		r.enqueue(main)
	default:
		e := er.Expr
		switch k := h.ExprKind(e); k.Tag {
		case ExprResolvedQualifier:
			runResolverForQualifierReceiver(h, main, info, e, k.Qualifier)
			r.enqueue(main)
			r.enqueueResolveTasksForQualifier(info)
		case ExprSuperReceiver:
			main.push(levelStep(EmptyRootGroup.Member(), memberLevel(expressionReceiver(*er), nil, false), info, DispatchReceiverKind))
			r.enqueue(main)
			r.enqueueResolveTasksForSuperReceiver(info, e)
		default:
			if info.IsImplicitInvoke() {
				r.enqueueResolveTasksForImplicitInvokeCall(info, *er)
				return
			}
			runResolverForExpressionReceiver(h, main, info, *er, EmptyRootGroup)
			r.enqueue(main)
			r.enqueueResolveTasksForExpressionReceiver(info, main.names)
		}
	}
}

// ------------------------------------------------------------------ invoke extension

func (r *towerResolver) enqueueResolveTasksForQualifier(info *CallInfo) {
	if info.CallKind == KindFunction {
		r.enqueueResolveForExplicitReceiver(info, false)
	}
}

// enqueueResolveTasksForExpressionReceiver: names are the tower elements of the call's name
// (the main task's).
func (r *towerResolver) enqueueResolveTasksForExpressionReceiver(info *CallInfo, names *towerDataElementsForName) {
	if info.CallKind != KindFunction {
		return
	}
	h := r.ctx.h
	mayExist := explicitReceiverMayHaveVariable(h, expressionReceiver(*info.ExplicitReceiver), info.Name) || invokeReceiverMayExist(h, names, info.Name)
	if !mayExist && !VerifyTowerFusion {
		return
	}
	r.enqueueResolveForExplicitReceiver(info, !mayExist)
}

func (r *towerResolver) enqueueResolveTasksForNoReceiver(info *CallInfo, names *towerDataElementsForName) {
	if info.CallKind != KindFunction {
		return
	}
	mayExist := invokeReceiverMayExist(r.ctx.h, names, info.Name)
	if !mayExist && !VerifyTowerFusion {
		return
	}
	receiverInfo := info.AsImplicitInvokeReceiver()
	t := r.invokeReceiverTask(info, receiverInfo, false)
	t.predictedEmpty = !mayExist
	runResolverForNoReceiver(t, receiverInfo, false)
	r.enqueue(t)
}

func (r *towerResolver) enqueueResolveTasksForSuperReceiver(info *CallInfo, receiver ExprRef) {
	if info.CallKind != KindFunction {
		return
	}
	receiverInfo := info.AsImplicitInvokeReceiver()
	t := r.invokeReceiverTask(info, receiverInfo, false)
	t.push(levelStep(EmptyRootGroup.Member(), memberLevel(expressionReceiver(ExplicitReceiver{Expr: receiver}), nil, false), receiverInfo, DispatchReceiverKind))
	r.enqueue(t)
}

// enqueueResolveForExplicitReceiver is enqueueResolveForExplicitReceiver.
func (r *towerResolver) enqueueResolveForExplicitReceiver(original *CallInfo, predictedEmpty bool) {
	h := r.ctx.h
	receiverInfo := original.AsImplicitInvokeReceiver()
	t := r.invokeReceiverTask(original, receiverInfo, false)
	t.predictedEmpty = predictedEmpty
	er := receiverInfo.ExplicitReceiver
	if er == nil || er.IsStub {
		panic(fmt.Sprintf("calls: explicit receiver expected, got %+v", er))
	}
	if k := h.ExprKind(er.Expr); k.Tag == ExprResolvedQualifier {
		runResolverForQualifierReceiver(h, t, receiverInfo, er.Expr, k.Qualifier)
	} else {
		runResolverForExpressionReceiver(h, t, receiverInfo, *er, EmptyRootGroup)
	}
	r.enqueue(t)
	noReceiverInfo := receiverInfo.ReplaceExplicitReceiver(nil)
	t = r.invokeReceiverTask(original, noReceiverInfo, true)
	t.predictedEmpty = predictedEmpty
	runResolverForNoReceiver(t, noReceiverInfo, true)
	r.enqueue(t)
}

// invokeReceiverTask is enqueueInvokeReceiverTask (the task is returned for its steps to be
// filled).
func (r *towerResolver) invokeReceiverTask(info, invokeReceiverInfo *CallInfo, builtinExtensionMode bool) *towerTask {
	t := r.newTask(NewCandidateCollector(r.ctx.h.Arena()), NewCandidateFactory(r.ctx.h, invokeReceiverInfo), invokeReceiverInfo.Name)
	t.interceptInvokeReceiver = true
	t.onSuccessfulLevel = &invokeReceiverMode{builtinExtensionMode, info}
	return t
}

// enqueueResolverTasksForInvokeReceiverCandidates is enqueueResolverTasksForInvokeReceiverCandidates.
func (r *towerResolver) enqueueResolverTasksForInvokeReceiverCandidates(builtinExtensionMode bool, info *CallInfo, receiverGroup TowerGroup, candidates []*Candidate) {
	h := r.ctx.h
	x := h.Session().Ctx
	for _, c := range candidates {
		s := c.Symbol()
		var extensionFunctionType bool
		switch s.Kind {
		case SymbolCallable:
			extensionFunctionType = x.IsExtensionFunctionType(x.FullyExpandedType(h.ReturnType(s.Callable)))
		case SymbolClass:
		default:
			continue
		}
		if builtinExtensionMode && !extensionFunctionType {
			continue
		}
		useImplicitReceiverAsArgument := !builtinExtensionMode && extensionFunctionType && c.ExplicitReceiverKind == NoExplicitReceiver
		var receiver ExprRef
		if s.Kind == SymbolClass {
			var parent ExprRef
			hasParent := false
			if er := info.ExplicitReceiver; er != nil && !er.IsStub && h.ExprKind(er.Expr).Tag == ExprResolvedQualifier {
				parent, hasParent = er.Expr, true
			}
			q := buildResolvedQualifierForClass(h, s.Class, h.ExprSource(info.CallSite.Expr), parent, hasParent, nil)
			receiver = h.BuildResolvedQualifier(q)
			if c.LowestApplicability() == inference.K2NotFunctionAsOperator && slices.ContainsFunc(c.Diagnostics(), func(d *ResolutionDiagnostic) bool { return d.Kind == DNotFunctionAsOperator }) {
				h.MarkQualifierNotFunctionAsOperator(receiver, s.Class)
			}
		} else {
			req := InvokeReceiverRequest{Candidate: c, CallSite: info.CallSite}
			if !builtinExtensionMode {
				req.OriginalExplicitReceiver = info.ExplicitReceiver
			}
			e, ok := h.BuildInvokeReceiver(req)
			if !ok {
				continue
			}
			receiver = e
		}
		if h.ResolvedType(receiver).Kind() == sema.KError {
			continue
		}
		var common *Candidate
		if !builtinExtensionMode {
			common = c
		}
		invokeInfo := info.ForInvoke(ExplicitReceiver{Expr: receiver}, common)
		if builtinExtensionMode {
			er := info.ExplicitReceiver
			if er == nil || er.IsStub {
				panic("calls: explicit receiver of x.f()")
			}
			invokeInfo = invokeInfo.WithReceiverAsArgument(h, PositionalArgument(er.Expr, h.ExprSource(er.Expr)))
		}
		r.enqueueResolverTasksForInvoke(invokeInfo, ExplicitReceiver{Expr: receiver}, builtinExtensionMode, useImplicitReceiverAsArgument, receiverGroup)
	}
}

func (r *towerResolver) invokeFunctionTask(info *CallInfo, f *CandidateFactory) *towerTask {
	return r.newTask(r.collector, f, info.Name)
}

// enqueueResolverTasksForInvoke is enqueueResolverTasksForInvoke.
func (r *towerResolver) enqueueResolverTasksForInvoke(info *CallInfo, receiver ExplicitReceiver, builtinExtensionMode, useImplicitReceiverAsArgument bool, receiverGroup TowerGroup) {
	f := NewCandidateFactory(r.ctx.h, info)
	if builtinExtensionMode {
		t := r.invokeFunctionTask(info, f)
		runResolverForBuiltinInvokeExtensionWithExplicitArgument(t, info, receiver, receiverGroup)
		r.enqueue(t)
		return
	}
	if useImplicitReceiverAsArgument {
		t := r.invokeFunctionTask(info, f)
		runResolverForBuiltinInvokeExtensionWithImplicitArgument(t, info, receiver, receiverGroup)
		r.enqueue(t)
	}
	t := r.invokeFunctionTask(info, f)
	runResolverForInvoke(r.ctx.h, t, info, receiver, receiverGroup)
	r.enqueue(t)
}

// enqueueResolveTasksForImplicitInvokeCall is enqueueResolveTasksForImplicitInvokeCall
// (x.(f)(), (expr)()).
func (r *towerResolver) enqueueResolveTasksForImplicitInvokeCall(info *CallInfo, receiver ExplicitReceiver) {
	f := NewCandidateFactory(r.ctx.h, info)
	g := EmptyRootGroupForInvokeReceiver
	t := r.invokeFunctionTask(info, f)
	runResolverForInvoke(r.ctx.h, t, info, receiver, g)
	r.enqueue(t)
	t = r.invokeFunctionTask(info, f)
	runResolverForBuiltinInvokeExtensionWithExplicitArgument(t, info, receiver, g)
	r.enqueue(t)
	t = r.invokeFunctionTask(info, f)
	runResolverForBuiltinInvokeExtensionWithImplicitArgument(t, info, receiver, g)
	r.enqueue(t)
}

func levelStep(g TowerGroup, l towerLevel, info *CallInfo, k ExplicitReceiverKind) step {
	return step{kind: stepLevel, group: g, level: l, info: info, explicitReceiverKind: k}
}

func scopeLevel(s levelScope, extensionReceiver *receiverValue) towerLevel {
	f := filterBoth
	if extensionReceiver == nil {
		f = filterOnlyNested
	}
	return towerLevel{Kind: levelScopeBased, Scope: s, GivenExtensionReceiver: extensionReceiver, ConstructorFilter: f}
}

func memberLevel(receiver, extensionReceiver *receiverValue, skipSynthetics bool) towerLevel {
	return towerLevel{Kind: levelDispatchReceiverMember, DispatchReceiver: receiver, GivenExtensionReceiver: extensionReceiver, SkipSynthetics: skipSynthetics}
}

func localLevelScope(i int) levelScope { return levelScope{Kind: levelScopeLocal, Index: uint32(i)} }
func nonLocalLevelScope(d int) levelScope {
	return levelScope{Kind: levelScopeNonLocal, Index: uint32(d)}
}

// isHidesMembersName is HIDES_MEMBERS_NAME_LIST.
func isHidesMembersName(name sema.Name) bool {
	s := name.String()
	return s == "forEach" || s == "addSuppressed"
}

func hidesMembersLevel(scope *resolver.Scope, receiver *receiverValue) towerLevel {
	return towerLevel{Kind: levelScopeBased, Scope: levelScope{Kind: levelScopeOwn, Own: &towerdata.Scope{Kind: towerdata.ClassifierScope, Classifier: scope}},
		GivenExtensionReceiver: receiver, WithHideMembersOnly: true, ConstructorFilter: filterBoth}
}

// processExtensionsThatHideMembers is processExtensionsThatHideMembers.
func processExtensionsThatHideMembers(h Host, t *towerTask, info *CallInfo, receiver *receiverValue, parent TowerGroup, k ExplicitReceiverKind) {
	if info.CallKind != KindFunction || !isHidesMembersName(info.Name) {
		return
	}
	for i, scope := range h.FileImportsScope() {
		t.push(levelStep(parent.TopPrioritized(i), hidesMembersLevel(scope, receiver), info, k))
	}
}

// runResolverForExpressionReceiver is runResolverForExpressionReceiver: its steps are generated
// lazily (expressionReceiverStep).
func runResolverForExpressionReceiver(_ Host, t *towerTask, info *CallInfo, receiver ExplicitReceiver, parent TowerGroup) {
	t.push(step{kind: stepExpressionReceiverRest, info: info, group: parent, level: towerLevel{DispatchReceiver: expressionReceiver(receiver)}})
}

// expressionReceiverStep is the step at or after position from of the
// runResolverForExpressionReceiver enumeration (the extensions that hide members, the member
// level, the local scopes, then for each non-local element its scope level and the member level
// of its implicit receiver), with the position after it.
func expressionReceiverStep(h Host, n *towerDataElementsForName, from int, info *CallInfo, value *receiverValue, parent TowerGroup) (step, int, bool) {
	i := from
	hides := 0
	if info.CallKind == KindFunction && isHidesMembersName(info.Name) {
		hides = len(h.FileImportsScope())
	}
	if i < hides {
		return levelStep(parent.TopPrioritized(i), hidesMembersLevel(h.FileImportsScope()[i], value), info, ExtensionReceiverKind), i + 1, true
	}
	i -= hides
	if i == 0 {
		return levelStep(parent.Member(), memberLevel(value, nil, false), info, DispatchReceiverKind), from + 1, true
	}
	if info.IsNonTrivialCollectionLiteralCall() {
		return step{}, 0, false
	}
	i--
	if i < len(n.locals) {
		return levelStep(parent.Local(n.locals[i].index), scopeLevel(localLevelScope(i), value), info, ExtensionReceiverKind), from + 1, true
	}
	i -= len(n.locals)
	for ; ; i, from = i+1, from+1 {
		d := i / 2
		if d >= len(n.nonLocalInnerFirst) {
			return step{}, 0, false
		}
		lexical := n.nonLocal(d)
		if i%2 == 0 {
			if !lexical.IsLocal && lexical.Scope.Kind != 0 {
				return levelStep(parent.NonLocal(d), scopeLevel(nonLocalLevelScope(d), value), info, ExtensionReceiverKind), from + 1, true
			}
		} else if r := lexical.ImplicitReceiver; r != nil {
			return levelStep(parent.Implicit(d).Member(), memberLevel(implicitReceiver(r), value, false), info, ExtensionReceiverKind), from + 1, true
		}
	}
}

// runResolverForNoReceiver is runResolverForNoReceiver: its steps are generated lazily
// (noReceiverStep).
func runResolverForNoReceiver(t *towerTask, info *CallInfo, skipSynthetics bool) {
	t.push(step{kind: stepNoReceiverRest, info: info, skipSynthetics: skipSynthetics})
}

// noReceiverStep is the step at or after position from of the runResolverForNoReceiver
// enumeration (local scopes, then for each non-local element its scope level and its implicit
// receiver block), with the position after it.
func noReceiverStep(n *towerDataElementsForName, from int, info *CallInfo, skipSynthetics bool) (step, int, bool) {
	nLocals := len(n.locals)
	i := from
	if i < nLocals {
		index := n.locals[i].index
		key := scopeKey{index: uint32(index)}
		s := levelStep(EmptyRootGroup.Local(index), scopeLevel(localLevelScope(i), nil), info, NoExplicitReceiver)
		s.onEmpty, s.onEmptyScope, s.guard, s.guardScope = onEmptyAddEmptyScope, key, guardVariableAccessOrScopeNotEmpty, key
		return s, i + 1, true
	}
	total := len(n.nonLocalInnerFirst)
	for {
		j := i - nLocals
		depth := j / 2
		if depth >= total {
			return step{}, 0, false
		}
		lexical := n.nonLocal(depth)
		if j%2 == 0 {
			if !lexical.IsLocal && lexical.Scope.Kind != 0 {
				key := scopeKey{nonLocal: true, index: uint32(depth)}
				l := towerLevel{Kind: levelScopeBased, Scope: nonLocalLevelScope(depth), ConstructorFilter: filterOnlyNested}
				if o := lexical.StaticScopeOwnerSymbol; o != 0 {
					l.StaticsReceiver = &staticsReceiver{Class: o}
				}
				s := levelStep(EmptyRootGroup.NonLocal(depth), l, info, NoExplicitReceiver)
				s.onEmpty, s.onEmptyScope, s.guard, s.guardScope = onEmptyAddEmptyScope, key, guardVariableAccessOrScopeNotEmpty, key
				return s, i + 1, true
			}
		} else if r := lexical.ImplicitReceiver; r != nil {
			return step{kind: stepImplicitReceiverBlock, receiver: r, depth: depth, group: EmptyRootGroup.Implicit(depth), info: info, skipSynthetics: skipSynthetics}, i + 1, true
		}
		i++
	}
}

// implicitReceiverBlockStep is the level of processCandidatesWithGivenImplicitReceiverAsValue at
// position b.next of block b (receiver b.receiver as b.value at b.depth, parent group b.group),
// and the position after it; false past the last. In order: the hides-members levels of the
// imports, the receiver's members, the local scopes, then per non-local element its scope and its
// implicit receiver. Most calls stop at an early level, so the levels are made when reached.
func implicitReceiverBlockStep(h Host, n *towerDataElementsForName, b *step) (step, int, bool) {
	info, parent, value, i := b.info, b.group, b.value, b.next
	hides := 0
	if info.CallKind == KindFunction && isHidesMembersName(info.Name) {
		imports := h.FileImportsScope()
		if i < len(imports) {
			return levelStep(parent.TopPrioritized(i), hidesMembersLevel(imports[i], value), info, NoExplicitReceiver), i + 1, true
		}
		hides = len(imports)
	}
	p := i - hides
	if p == 0 {
		s := levelStep(parent.Member(), memberLevel(value, nil, b.skipSynthetics), info, NoExplicitReceiver)
		s.onEmpty, s.onEmptyDepth = onEmptyAddEmptyImplicitReceiver, uint32(b.depth)
		return s, i + 1, true
	}
	if l := p - 1; l < len(n.locals) {
		key := scopeKey{index: uint32(n.locals[l].index)}
		s := levelStep(parent.Local(n.locals[l].index), scopeLevel(localLevelScope(l), value), info, NoExplicitReceiver)
		s.onEmpty, s.onEmptyScope, s.guard, s.guardScope = onEmptyAddEmptyScope, key, guardScopeNotEmpty, key
		return s, i + 1, true
	}
	for {
		j := p - 1 - len(n.locals)
		d := j / 2
		if d >= len(n.nonLocalInnerFirst) {
			return step{}, 0, false
		}
		lexical := n.nonLocal(d)
		if j%2 == 0 {
			if !lexical.IsLocal && lexical.Scope.Kind != 0 {
				key := scopeKey{nonLocal: true, index: uint32(d)}
				s := levelStep(parent.NonLocal(d), scopeLevel(nonLocalLevelScope(d), value), info, NoExplicitReceiver)
				s.onEmpty, s.onEmptyScope, s.guard, s.guardScope = onEmptyAddEmptyScope, key, guardScopeNotEmpty, key
				return s, i + 1, true
			}
		} else if r := lexical.ImplicitReceiver; r != nil {
			s := levelStep(parent.Implicit(d), memberLevel(implicitReceiver(r), value, false), info, NoExplicitReceiver)
			s.guard, s.guardDepth = guardImplicitReceiverNotEmpty, uint32(d)
			return s, i + 1, true
		}
		i++
		p++
	}
}

// runResolverForQualifierReceiver is runResolverForQualifierReceiver.
func runResolverForQualifierReceiver(h Host, t *towerTask, info *CallInfo, receiver ExprRef, q *ResolvedQualifier) {
	ss := h.Session().Scopes
	// createQualifierReceiver: the class (fullyExpandedClass: none for an alias whose expansion is
	// not found) or package of the qualifier.
	if class := q.ExpandedClass; class != 0 {
		// processCallableScope: static members of the class.
		if statics := ss.StaticCallableMemberScope(class); statics != nil {
			l := towerLevel{Kind: levelScopeBased, Scope: levelScope{Kind: levelScopeOwn, Own: &towerdata.Scope{Kind: towerdata.MemberScope, Member: statics}},
				ConstructorFilter: filterOnlyNested, StaticsReceiver: &staticsReceiver{Explicit: ExplicitReceiver{Expr: receiver}}}
			t.push(levelStep(QualifierOrClassifierTowerGroup(), l, info, NoExplicitReceiver))
		}
		// processClassifierScope: nested classes (constructors of nested classes, objects).
		isAlias := q.Symbol != 0 && q.Symbol.Data().Like.Tag == sema.LikeTypeAlias
		if info.CallKind == KindCallableReference || !isAlias {
			if nested := ss.NestedClassifierScope(class); nested != nil {
				l := towerLevel{Kind: levelScopeBased, Scope: levelScope{Kind: levelScopeOwn, Own: &towerdata.Scope{Kind: towerdata.MemberScope, Member: nested}},
					ConstructorFilter: filterOnlyNested}
				t.push(levelStep(QualifierOrClassifierTowerGroup(), l, info, NoExplicitReceiver))
			}
		}
	} else {
		// A package qualifier: its member scope.
		scope := &resolver.Scope{Kind: resolver.ScopePackageMember, Package: q.Package}
		t.push(levelStep(QualifierOrClassifierTowerGroup(), scopeLevel(levelScope{Kind: levelScopeOwn, Own: &towerdata.Scope{Kind: towerdata.ClassifierScope, Classifier: scope}}, nil),
			info, NoExplicitReceiver))
	}
	if q.Symbol != 0 {
		if lhs := info.LhsAsType(); lhs != nil {
			stub := ExplicitReceiver{IsStub: true, StubType: lhs.Type, StubSource: h.ExprSource(receiver)}
			runResolverForExpressionReceiver(h, t, info.ReplaceExplicitReceiver(&stub), stub, QualifierValueTowerGroup())
		}
		if q.AccessedObjectSymbol != 0 && len(q.TypeArguments) == 0 {
			runResolverForExpressionReceiver(h, t, info, ExplicitReceiver{Expr: receiver}, QualifierValueTowerGroup())
		}
	}
}

// runResolverForInvoke is InvokeFunctionResolveTask.runResolverForInvoke.
func runResolverForInvoke(h Host, t *towerTask, info *CallInfo, invokeReceiver ExplicitReceiver, receiverGroup TowerGroup) {
	withReceiver := func(g TowerGroup) TowerGroup { return g.InvokeReceiver(receiverGroup, InvokePriorityCommonInvoke) }
	if !invokeReceiver.IsStub {
		if k := h.ExprKind(invokeReceiver.Expr); k.Tag == ExprResolvedQualifier && k.Qualifier.AccessedObjectSymbol == 0 {
			return
		}
	}
	value := expressionReceiver(invokeReceiver)
	t.push(levelStep(withReceiver(EmptyRootGroup.Member()), memberLevel(value, nil, false), info, DispatchReceiverKind))
	n := t.names
	for i, l := range n.locals {
		t.push(levelStep(withReceiver(EmptyRootGroup.Local(l.index)), scopeLevel(localLevelScope(i), value), info, ExtensionReceiverKind))
	}
	for d := range len(n.nonLocalInnerFirst) {
		lexical := n.nonLocal(d)
		if !lexical.IsLocal && lexical.Scope.Kind != 0 {
			t.push(levelStep(withReceiver(EmptyRootGroup.NonLocal(d)), scopeLevel(nonLocalLevelScope(d), value), info, ExtensionReceiverKind))
		}
		if r := lexical.ImplicitReceiver; r != nil {
			t.push(levelStep(withReceiver(EmptyRootGroup.Implicit(d).Member()), memberLevel(implicitReceiver(r), value, false), info, ExtensionReceiverKind))
		}
	}
}

// runResolverForBuiltinInvokeExtensionWithExplicitArgument is
// runResolverForBuiltinInvokeExtensionWithExplicitArgument.
func runResolverForBuiltinInvokeExtensionWithExplicitArgument(t *towerTask, info *CallInfo, invokeReceiver ExplicitReceiver, receiverGroup TowerGroup) {
	t.push(levelStep(EmptyRootGroup.Member().InvokeReceiver(receiverGroup, InvokePriorityInvokeExtension), memberLevel(expressionReceiver(invokeReceiver), nil, false),
		info, DispatchReceiverKind))
}

// runResolverForBuiltinInvokeExtensionWithImplicitArgument is
// runResolverForBuiltinInvokeExtensionWithImplicitArgument.
func runResolverForBuiltinInvokeExtensionWithImplicitArgument(t *towerTask, info *CallInfo, invokeReceiver ExplicitReceiver, receiverGroup TowerGroup) {
	for _, r := range t.names.implicitReceivers() {
		g := EmptyRootGroup.Implicit(r.depth).InvokeExtensionWithImplicitReceiver().InvokeReceiver(receiverGroup, InvokePriorityInvokeExtension)
		s := levelStep(g, memberLevel(expressionReceiver(invokeReceiver), nil, false), info, DispatchReceiverKind)
		s.receiverAsArgument = r.receiver
		t.push(s)
	}
}

// ----------------------------------------------------------------------------- entry points

// RunResolver is FirTowerResolver.runResolver(info, context, collector, manager,
// candidateFactory); factory nil for a new one.
func RunResolver(h Host, info *CallInfo, collector *CandidateCollector, factory *CandidateFactory) *CandidateCollector {
	if factory == nil {
		factory = NewCandidateFactory(h, info)
	}
	start, sampled := towerTime.Start()
	r := takeResolver(h, collector)
	r.enqueueResolutionTasks(info, factory)
	r.runTasks()
	if sampled {
		towerTime.Stop(start)
	}
	if VerifyTowerFusion {
		for _, t := range r.tasks {
			if t.predictedEmpty {
				checkPredictedEmpty(t, info.Name)
			}
		}
	}
	if perfcount.On {
		for _, t := range r.tasks {
			if t.interceptInvokeReceiver {
				invokeTasks.Add(1)
				if c := t.collector; len(c.candidates) == 0 && !c.MetInapplicableCandidate {
					invokeEmpty.Add(1)
				}
			}
		}
	}
	r.release()
	putResolver(r)
	return collector
}

// RunResolverForDelegatingConstructor is FirTowerResolver.runResolverForDelegatingConstructor(
// info, constructedType, derivedClass); outerType 0 for none.
func RunResolverForDelegatingConstructor(h Host, info *CallInfo, constructedType, outerType sema.TypeId, collector *CandidateCollector) *CandidateCollector {
	ss := h.Session()
	if constructedType.Kind() != sema.KClass {
		return collector
	}
	class, ok := ss.Resolver.ClassOfType(ss.SessionId, constructedType)
	if !ok {
		return collector
	}
	if class, ok = fullyExpandedClass(h, class); !ok {
		return collector
	}
	var dispatch *towerdata.ImplicitValue
	if outerType != 0 {
		rs := h.TowerDataContext().ImplicitReceivers()
		for i := len(rs) - 2; i >= 0; i-- {
			if ss.Ctx.IsSubtypeOfTypes(rs[i].Type(), outerType, false) {
				dispatch = rs[i]
				break
			}
		}
	}
	factory := NewCandidateFactory(h, info)
	// constructedType.delegatingConstructorScope(derivedClass, outerType): the constructors of an
	// inner class with the type arguments of the outer type.
	sub := memberscope.EmptySubstitutor
	if outerType != 0 {
		if outerType.Kind() != sema.KClass {
			return collector
		}
		outerClass, ok := ss.Resolver.ClassLike(ss.SessionId, outerType.ClassId())
		if !ok {
			return collector
		}
		sub = ss.Scopes.SubstitutorForScope(outerClass.Data().TypeParameters, outerType)
	}
	var constructors []sema.CallableSymbol
	processConstructorsOf(h, class, sub, func(c sema.CallableSymbol) { constructors = append(constructors, c) })
	for _, c := range constructors {
		var d *AtomExpr
		if dispatch != nil {
			d = &AtomExpr{Kind: AtomExprImplicit, Value: dispatch, Type: dispatch.Type()}
		}
		candidate := factory.CreateCandidate(h, info, CandidateSymbol{Kind: SymbolCallable, Callable: c}, NoExplicitReceiver, OriginScope{}, d, nil, false, false)
		if outerType != 0 && dispatch == nil {
			candidate.AddDiagnostic(&ResolutionDiagnostic{Kind: DMissingInnerClassConstructorReceiver, Class: class})
		}
		a := ProcessCandidate(h, candidate, true, false)
		collector.ConsumeProcessedCandidate(EmptyRootGroup.Member(), candidate, a)
	}
	return collector
}
