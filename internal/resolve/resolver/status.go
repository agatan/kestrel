package resolver

// Port of phases/status.rs: the STATUS phase (FirStatusResolveProcessor,
// FirStatusResolveTransformer, FirStatusResolver.resolveStatus) for the non-local
// declarations of the source sessions. Supertypes are resolved first
// (forceResolveStatusesOfSupertypes), so overridden members have their statuses.

import (
	"fmt"
	"sync"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/resolve/memberscope"
	"github.com/agatan/kestrel/internal/sema"
)

// statusPhase is FirStatusResolveProcessor over the sessions of a resolver.
type statusPhase struct {
	r *Resolver
	// computed are the classes whose members are resolved (StatusComputationStatus.Computed).
	computed classSet
}

// statusWalker resolves on one goroutine: the recursion of a file's resolution (supertypes,
// outer classes) never leaves it, so the classes being resolved (Computing) are local to it.
type statusWalker struct {
	*statusPhase
	computing map[sema.ClassSymbol]struct{}
}

func (p *statusPhase) walker() *statusWalker {
	return &statusWalker{p, map[sema.ClassSymbol]struct{}{}}
}

// guarded runs f unless class is being resolved by this walker; whether it ran.
func (p *statusWalker) guarded(class sema.ClassSymbol, f func()) bool {
	if _, ok := p.computing[class]; ok {
		return false
	}
	p.computing[class] = struct{}{}
	defer delete(p.computing, class)
	f()
	return true
}

// publishStatus publishes a computed status; a racing computation must have computed the same.
func publishStatus(cell *sema.Once[sema.Status], st sema.Status, what any) {
	if !cell.Set(st) {
		if existing, _ := cell.Get(); existing != st {
			panic(fmt.Sprintf("resolver: conflicting statuses computed for %v: %+v and %+v", what, existing, st))
		}
	}
}

type declStatusKind uint8

const (
	statusRegularClass declStatusKind = iota
	statusTypeAlias
	statusFunction
	statusProperty
	statusPropertyAccessor
	statusConstructor
	statusBackingField
	statusEnumEntry
)

// containingClass is the containing class of a member: its symbol and declaration.
type containingClass struct {
	symbol sema.ClassSymbol
	decl   *hir.Decl
}

func (c *containingClass) classKind() (sema.ClassKind, bool) {
	if cd, ok := c.decl.Kind.(*hir.ClassDecl); ok {
		return cd.ClassKind, true
	}
	return 0, false
}

func (c *containingClass) isAnonymousObject() bool {
	cd, ok := c.decl.Kind.(*hir.ClassDecl)
	return ok && cd.IsAnonymousObject
}

func (c *containingClass) isInterface() bool {
	k, ok := c.classKind()
	return ok && k == sema.KindInterface
}

func (c *containingClass) status() sema.Status {
	st, ok := c.symbol.Data().Status.Get()
	if !ok {
		panic(fmt.Sprintf("resolver: status of %v is not resolved before its members", c.symbol.ClassId()))
	}
	return st
}

// containingProperty is the containing property of an accessor or backing field.
type containingProperty struct {
	status sema.Status
}

// RunStatusPhase resolves every non-local declaration of every session (in parallel per file).
func RunStatusPhase(r *Resolver) {
	p := &statusPhase{r: r}
	parallel(allFiles(r), func(f fileRef) { p.walker().resolveFile(f.session, f.idx) })
}

// RunStatusPhaseSequential is the sequential variant.
func RunStatusPhaseSequential(r *Resolver) {
	p := &statusPhase{r: r}
	w := p.walker()
	for _, f := range allFiles(r) {
		w.resolveFile(f.session, f.idx)
	}
}

func (p *statusWalker) file(session sema.SessionId, idx uint32) (*hir.File, *FileSymbols) {
	s := p.r.Session(session)
	return s.File(idx), &s.Sources.FileSymbols[idx]
}

func isClassLikeDecl(d *hir.Decl) bool {
	switch d.Kind.(type) {
	case *hir.ClassDecl, *hir.TypeAliasDecl:
		return true
	}
	return false
}

// resolveFile is FirStatusResolveTransformer.transformFile.
func (p *statusWalker) resolveFile(session sema.SessionId, idx uint32) {
	file, syms := p.file(session, idx)
	for _, d := range file.Declarations {
		if !isClassLikeDecl(file.Arena.Decl(d)) {
			p.resolveMember(session, file, syms, d, nil)
		}
	}
	for _, d := range file.Declarations {
		if isClassLikeDecl(file.Arena.Decl(d)) {
			p.resolveClassifierTree(session, file, syms, d, nil)
		}
	}
}

func (p *statusWalker) resolveClassifierTree(session sema.SessionId, file *hir.File, syms *FileSymbols, d sema.DeclId, outer *containingClass) {
	decl := file.Arena.Decl(d)
	s := syms.Get(d)
	if s.Kind != DeclClass {
		panic(fmt.Sprintf("resolver: classifier declaration %T with symbol %+v", decl.Kind, s))
	}
	switch k := decl.Kind.(type) {
	case *hir.TypeAliasDecl:
		st := p.resolveStatusWith(session, file, decl, statusTypeAlias, outer, nil, nil, 0, false, s.Class)
		publishStatus(&s.Class.Data().Status, st, s.Class.ClassId())
	case *hir.ClassDecl:
		p.resolveClass(s.Class)
		this := &containingClass{s.Class, decl}
		for _, m := range k.Declarations {
			if isClassLikeDecl(file.Arena.Decl(m)) {
				p.resolveClassifierTree(session, file, syms, m, this)
			}
		}
	}
}

// resolveClass is FirStatusResolveTransformer.transformClassContent / the designated
// transformer for a supertype: forces the supertypes, resolves the class status and its
// members' statuses.
func (p *statusWalker) resolveClass(class sema.ClassSymbol) {
	if p.computed.Has(class) {
		return
	}
	if p.guarded(class, func() { p.resolveClassComputing(class) }) {
		p.computed.Add(class)
	}
}

func (p *statusWalker) resolveClassComputing(class sema.ClassSymbol) {
	o := class.Data().Origin
	if o.Kind != sema.OriginSource {
		panic(fmt.Sprintf("resolver: STATUS of non-source class %v", class.ClassId()))
	}
	p.forceResolveStatusesOfSupertypes(o.Session, class)
	_, idx := p.r.FileLoc(o.File)
	file, syms := p.file(o.Session, idx)
	d := file.Arena.Decl(o.Decl)
	outer := p.ensureOuterClassStatus(o.Session, class)
	p.resolveClassStatus(o.Session, file, class, d, outer)
	c, ok := d.Kind.(*hir.ClassDecl)
	if !ok {
		panic(fmt.Sprintf("resolver: class symbol %v for %T", class.ClassId(), d.Kind))
	}
	this := &containingClass{class, d}
	for _, m := range c.Declarations {
		if !isClassLikeDecl(file.Arena.Decl(m)) {
			p.resolveMember(o.Session, file, syms, m, this)
		}
	}
}

// ensureOuterClassStatus is the containing class of a nested class with its status resolved
// (computeOnlyClassStatus for outer classes of a designated class).
func (p *statusWalker) ensureOuterClassStatus(session sema.SessionId, class sema.ClassSymbol) *containingClass {
	outerId, ok := class.ClassId().Outer()
	if !ok {
		return nil
	}
	outer, ok := p.r.ClassLike(session, outerId)
	if !ok {
		return nil
	}
	o := outer.Data().Origin
	if o.Kind != sema.OriginSource {
		return nil
	}
	file := p.r.HirFile(o.File)
	d := file.Arena.Decl(o.Decl)
	if _, ok := outer.Data().Status.Get(); !ok {
		outerOuter := p.ensureOuterClassStatus(o.Session, outer)
		p.resolveClassStatus(o.Session, file, outer, d, outerOuter)
	}
	return &containingClass{outer, d}
}

func (p *statusWalker) resolveClassStatus(session sema.SessionId, file *hir.File, class sema.ClassSymbol, d *hir.Decl, outer *containingClass) {
	if _, ok := class.Data().Status.Get(); ok {
		return
	}
	st := p.resolveStatusWith(session, file, d, statusRegularClass, outer, nil, nil, 0, false, class)
	publishStatus(&class.Data().Status, st, class.ClassId())
}

// forceResolveStatusesOfSupertypes is StatusComputationSession.forceResolveStatusesOfSupertypes.
func (p *statusWalker) forceResolveStatusesOfSupertypes(session sema.SessionId, class sema.ClassSymbol) {
	sts, ok := class.Data().Supertypes.Get()
	if !ok {
		panic(fmt.Sprintf("resolver: STATUS of %v before its SUPERTYPES", class.ClassId()))
	}
	for _, t := range sts {
		if t.Kind() != sema.KClass {
			continue
		}
		if s, ok := p.r.ClassLike(session, t.ClassId()); ok {
			p.forceResolveStatusOfCorrespondingClass(session, s)
		}
	}
}

func (p *statusWalker) forceResolveStatusOfCorrespondingClass(session sema.SessionId, s sema.ClassSymbol) {
	switch s.Data().Like.Tag {
	case sema.LikeClass:
		if s.Data().Origin.Kind == sema.OriginSource {
			p.resolveClass(s)
			return
		}
		if p.computed.Has(s) {
			return
		}
		if p.guarded(s, func() {
			if _, ok := s.Data().Supertypes.Get(); ok {
				p.forceResolveStatusesOfSupertypes(session, s)
			}
		}) {
			p.computed.Add(s)
		}
	case sema.LikeTypeAlias:
		if e, ok := s.Data().AliasExpansion.Get(); ok && e.Kind() == sema.KClass {
			if x, ok := p.r.ClassLike(session, e.ClassId()); ok {
				p.forceResolveStatusOfCorrespondingClass(session, x)
			}
		}
	}
}

func statusOf(s sema.CallableSymbol) sema.Status {
	st, ok := s.Data().Status.Get()
	if !ok {
		panic(fmt.Sprintf("resolver: overridden %v has no resolved status", s.Data().Id))
	}
	return st
}

func accessorsResolved(s sema.CallableSymbol) bool {
	a, ok := s.Data().Accessors.Get()
	if !ok {
		return true
	}
	for _, x := range []sema.CallableSymbol{a.Getter, a.Setter, a.BackingField} {
		if x != 0 {
			if _, ok := x.Data().Status.Get(); !ok {
				return false
			}
		}
	}
	return true
}

// resolveMember resolves a member declaration (function, property, constructor, enum entry).
func (p *statusWalker) resolveMember(session sema.SessionId, file *hir.File, syms *FileSymbols, d sema.DeclId, class *containingClass) {
	decl := file.Arena.Decl(d)
	s := syms.Get(d)
	if s.Kind == DeclNone {
		return
	}
	if s.Kind != DeclCallable {
		panic(fmt.Sprintf("resolver: member %T has symbol %+v", decl.Kind, s))
	}
	symbol := s.Callable
	_, isProperty := decl.Kind.(*hir.PropertyDecl)
	if _, ok := symbol.Data().Status.Get(); ok && !isProperty {
		return
	}
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		overridden := statusesOf(p.overridden(session, symbol, class, memberscope.OverriddenFunction))
		var rawVisibilityOverride sema.Visibility
		hasOverride := false
		if class != nil {
			if pd, ok := componentFunctionProperty(file, class.decl, d); ok {
				if ps := syms.Get(pd); ps.Kind == DeclCallable {
					p.resolveMember(session, file, syms, pd, class)
					rawVisibilityOverride, hasOverride = statusOf(ps.Callable).Visibility, true
				}
			}
		}
		st := p.resolveStatusWith(session, file, decl, statusFunction, class, nil, overridden, rawVisibilityOverride, hasOverride, 0)
		publishStatus(&symbol.Data().Status, st, symbol.Data().Id)
	case *hir.PropertyDecl:
		if _, ok := symbol.Data().Status.Get(); ok && accessorsResolved(symbol) {
			return
		}
		overriddenProperties := p.overridden(session, symbol, class, memberscope.OverriddenProperty)
		overridden := statusesOf(overriddenProperties)
		var overriddenSetters []sema.Status
		for _, o := range overriddenProperties {
			if a, ok := o.Data().Accessors.Get(); ok && a.Setter != 0 {
				overriddenSetters = append(overriddenSetters, statusOf(a.Setter))
			}
		}
		st := p.resolveStatusWith(session, file, decl, statusProperty, class, nil, overridden, 0, false, 0)
		publishStatus(&symbol.Data().Status, st, symbol.Data().Id)
		property := &containingProperty{st}
		accessors, _ := symbol.Data().Accessors.Get()
		if k.Getter != 0 && accessors.Getter != 0 {
			gst := p.resolveStatusWith(session, file, file.Arena.Decl(k.Getter), statusPropertyAccessor, class, property, nil, 0, false, 0)
			publishStatus(&accessors.Getter.Data().Status, gst, accessors.Getter.Data().Id)
		}
		if k.Setter != 0 && accessors.Setter != 0 {
			sst := p.resolveStatusWith(session, file, file.Arena.Decl(k.Setter), statusPropertyAccessor, class, property, overriddenSetters, 0, false, 0)
			publishStatus(&accessors.Setter.Data().Status, sst, accessors.Setter.Data().Id)
		}
		if k.BackingField != 0 && accessors.BackingField != 0 {
			fst := p.resolveStatusWith(session, file, file.Arena.Decl(k.BackingField), statusBackingField, class, property, nil, 0, false, 0)
			publishStatus(&accessors.BackingField.Data().Status, fst, accessors.BackingField.Data().Id)
		}
	case *hir.ConstructorDecl:
		st := p.resolveStatusWith(session, file, decl, statusConstructor, class, nil, nil, 0, false, 0)
		publishStatus(&symbol.Data().Status, st, symbol.Data().Id)
	case *hir.EnumEntryDecl:
		st := p.resolveStatusWith(session, file, decl, statusEnumEntry, class, nil, nil, 0, false, 0)
		publishStatus(&symbol.Data().Status, st, symbol.Data().Id)
	default:
		panic(fmt.Sprintf("resolver: unexpected member %T with a callable symbol", decl.Kind))
	}
}

func statusesOf(cs []sema.CallableSymbol) []sema.Status {
	out := make([]sema.Status, len(cs))
	for i, c := range cs {
		out[i] = statusOf(c)
	}
	return out
}

// overridden is getOverriddenFunctions / getOverriddenProperties: the direct overridden
// members visible for overriding, through the containing class's use-site scope.
func (p *statusWalker) overridden(session sema.SessionId, symbol sema.CallableSymbol, class *containingClass, kind memberscope.OverriddenKind) []sema.CallableSymbol {
	if class == nil {
		return nil
	}
	ss := p.r.ScopeSession(session)
	scope := ss.UnsubstitutedScope(class.symbol)
	memberscope.Prewarm(scope, kind, symbol.Name())
	module := memberscope.ModuleKeyOf(symbol.Data().Origin)
	pkg := symbol.Data().Id.Package
	var result []sema.CallableSymbol
	memberscope.ProcessDirectOverriddenWithBaseScope(scope, kind, symbol, func(o sema.CallableSymbol, _ memberscope.TypeScope) memberscope.ProcessorAction {
		if memberscope.IsVisibleForOverriding(ss.Env, module, pkg, o) {
			result = append(result, o)
		}
		return memberscope.Next
	})
	return result
}

func isCallableStatusKind(k declStatusKind) bool {
	return k != statusRegularClass && k != statusTypeAlias
}

// resolveStatusWith is FirStatusResolver.resolveStatus(declaration, status, containingClass,
// containingProperty, isLocal = false, overriddenStatuses), starting from the raw status of the
// declared modifiers transformed by the compiler plugins' status transformers. thisClass is the
// symbol of a class-like decl.
func (p *statusWalker) resolveStatusWith(session sema.SessionId, file *hir.File, decl *hir.Decl, kind declStatusKind, class *containingClass,
	property *containingProperty, overridden []sema.Status, rawVisibilityOverride sema.Visibility, hasRawVisibilityOverride bool, thisClass sema.ClassSymbol) sema.Status {
	m := decl.Modifiers
	flags := rawFlags(decl, kind, class)
	rawVisibility, hasRawVisibility := memberscope.VisibilityOfModifiers(m)
	if !hasRawVisibility && hasRawVisibilityOverride {
		rawVisibility, hasRawVisibility = rawVisibilityOverride, true
	}
	var visibility sema.Visibility
	switch {
	case hasRawVisibility:
		visibility = rawVisibility
	case m.Has(hir.ModLocal):
		visibility = sema.LocalVisibility
	default:
		visibility = p.resolveVisibility(session, decl, kind, class, property, overridden)
	}
	rawModality, hasRawModality := memberscope.ModalityOfModifiers(m)
	if hasRawModality && rawModality == sema.Sealed && kind != statusRegularClass {
		hasRawModality = false
	}
	target := statusTarget{kind: kind, isStatic: m.Has(hir.ModStatic)}
	switch kind {
	case statusRegularClass, statusTypeAlias:
		target.class = thisClass
	default:
		if class != nil {
			target.containingClass = class.symbol
		}
		if kind == statusPropertyAccessor && property != nil {
			target.accessorPropertyModality = property.status.Modality
		}
	}
	rawModality, hasRawModality = p.r.transformRawModality(session, target, rawModality, hasRawModality)
	var modality sema.Modality
	switch {
	case hasRawModality && rawModality == sema.Open && class != nil && class.isInterface() && !(hasOwnBodyOrAccessorBody(file, decl) || m.Has(hir.ModExpect)):
		modality = sema.Abstract
	case hasRawModality:
		modality = rawModality
	default:
		modality = resolveModality(file, decl, kind, class, property, rawVisibility, hasRawVisibility)
	}
	if len(overridden) > 0 {
		for _, bit := range [...]uint32{sema.StatusOperator, sema.StatusInfix} {
			for _, o := range overridden {
				if o.Has(bit) {
					flags |= bit
					break
				}
			}
		}
	}
	if kind == statusRegularClass && flags&sema.StatusValueClass != 0 {
		flags |= sema.StatusInline
	}
	if class != nil && class.status().Has(sema.StatusExpect) {
		flags |= sema.StatusExpect
	}
	if isCallableStatusKind(kind) && len(overridden) > 0 {
		flags |= overridden[0].Flags & (sema.StatusReturnValueMustUse | sema.StatusReturnValueIgnorable)
	}
	return sema.Status{Visibility: visibility, Modality: modality, Flags: flags}
}

// resolveVisibility is resolveVisibility.
func (p *statusWalker) resolveVisibility(session sema.SessionId, decl *hir.Decl, kind declStatusKind, class *containingClass, property *containingProperty, overridden []sema.Status) sema.Visibility {
	if kind == statusConstructor && class != nil && hasPrivateConstructor(class) {
		return sema.Private
	}
	fallback := sema.Public
	if kind == statusPropertyAccessor && property != nil {
		fallback = property.status.Visibility
	}
	if class != nil && class.status().Has(sema.StatusData) && kind == statusFunction && decl.Origin == hir.OriginDataClassMember && decl.Name == sema.KnownCopy {
		as, _ := class.symbol.Data().Annotations.Get()
		has := func(name string) bool {
			id := sema.TopLevelClassId(kotlinPackageFq, sema.NewName(name))
			for _, a := range as {
				if a.ClassId == id {
					return true
				}
			}
			return false
		}
		if has("ExposedCopyVisibility") {
			return sema.Public
		}
		if has("ConsistentCopyVisibility") {
			if v, ok := p.primaryConstructorVisibility(session, class); ok {
				return v
			}
		}
		return fallback
	}
	if len(overridden) == 0 {
		return fallback
	}
	max := overridden[0].Visibility
	for _, o := range overridden[1:] {
		c, ok := memberscope.CompareVisibilities(max, o.Visibility)
		if !ok {
			c = -1
		}
		if c < 0 {
			max = o.Visibility
		}
	}
	return memberscope.NormalizeVisibility(max)
}

// primaryConstructorVisibility is containingClass.primaryConstructorIfAny(session)?.fir?.visibility.
func (p *statusWalker) primaryConstructorVisibility(session sema.SessionId, class *containingClass) (sema.Visibility, bool) {
	c, ok := class.decl.Kind.(*hir.ClassDecl)
	o := class.symbol.Data().Origin
	if !ok || o.Kind != sema.OriginSource {
		return 0, false
	}
	_, idx := p.r.FileLoc(o.File)
	file, syms := p.file(session, idx)
	for _, m := range c.Declarations {
		if k, ok := file.Arena.Decl(m).Kind.(*hir.ConstructorDecl); ok && k.IsPrimary {
			p.resolveMember(session, file, syms, m, class)
			s := syms.Get(m)
			if s.Kind != DeclCallable {
				return 0, false
			}
			return statusOf(s.Callable).Visibility, true
		}
	}
	return 0, false
}

// componentFunctionProperty is the property whose componentFunctionSymbol is function.
func componentFunctionProperty(file *hir.File, class *hir.Decl, function sema.DeclId) (sema.DeclId, bool) {
	c, ok := class.Kind.(*hir.ClassDecl)
	if !ok {
		return 0, false
	}
	for _, m := range c.Declarations {
		if pd, ok := file.Arena.Decl(m).Kind.(*hir.PropertyDecl); ok && pd.ComponentFunction == function {
			return m, true
		}
	}
	return 0, false
}

// hasPrivateConstructor is FirClass.hasPrivateConstructor().
func hasPrivateConstructor(c *containingClass) bool {
	k, ok := c.classKind()
	return (ok && (k == sema.KindEnumClass || k == sema.KindEnumEntry)) || c.status().Modality == sema.Sealed || c.isAnonymousObject()
}

// hasOwnBodyOrAccessorBody is hasOwnBodyOrAccessorBody().
func hasOwnBodyOrAccessorBody(file *hir.File, decl *hir.Decl) bool {
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		return k.Body != nil
	case *hir.PropertyDecl:
		accessorBody := func(a sema.DeclId) bool {
			if a == 0 {
				return false
			}
			x, ok := file.Arena.Decl(a).Kind.(*hir.AccessorDecl)
			return ok && x.Body != nil
		}
		return k.Initializer != nil || accessorBody(k.Getter) || accessorBody(k.Setter)
	}
	return true
}

// resolveModality is resolveModality.
func resolveModality(file *hir.File, decl *hir.Decl, kind declStatusKind, class *containingClass, property *containingProperty, rawVisibility sema.Visibility, hasRawVisibility bool) sema.Modality {
	switch kind {
	case statusRegularClass:
		if c, ok := decl.Kind.(*hir.ClassDecl); ok && c.ClassKind == sema.KindInterface {
			return sema.Abstract
		}
		return sema.Final
	case statusTypeAlias:
		return sema.Final
	}
	switch {
	case class == nil, decl.Modifiers.Has(hir.ModStatic):
		return sema.Final
	case kind == statusPropertyAccessor && property != nil:
		return property.status.Modality
	case class.isInterface():
		switch {
		case hasRawVisibility && rawVisibility == sema.Private:
			return sema.Final
		case !hasOwnBodyOrAccessorBody(file, decl):
			return sema.Abstract
		}
		return sema.Open
	case decl.Modifiers.Has(hir.ModOverride):
		return sema.Open
	}
	return sema.Final
}

// rawFlags are the raw status flags of a declaration (FirDeclarationStatusImpl built by the raw
// builder).
func rawFlags(decl *hir.Decl, kind declStatusKind, class *containingClass) uint32 {
	m := decl.Modifiers
	flags := sema.StatusHasStableParameterNames
	set := func(bit hir.Modifiers, flag uint32) {
		if m.Has(bit) {
			flags |= flag
		}
	}
	set(hir.ModExpect, sema.StatusExpect)
	set(hir.ModActual, sema.StatusActual)
	set(hir.ModExternal, sema.StatusExternal)
	switch kind {
	case statusRegularClass:
		set(hir.ModInner, sema.StatusInner)
		set(hir.ModCompanion, sema.StatusCompanion)
		set(hir.ModData, sema.StatusData)
		set(hir.ModInline, sema.StatusInline)
		set(hir.ModValue, sema.StatusValueClass)
		set(hir.ModInline, sema.StatusValueClass)
		set(hir.ModFun, sema.StatusFunInterface)
	case statusTypeAlias:
	default:
		set(hir.ModOverride, sema.StatusOverride)
		set(hir.ModOperator, sema.StatusOperator)
		set(hir.ModInfix, sema.StatusInfix)
		set(hir.ModInline, sema.StatusInline)
		set(hir.ModTailrec, sema.StatusTailrec)
		set(hir.ModConst, sema.StatusConst)
		set(hir.ModLateinit, sema.StatusLateinit)
		set(hir.ModSuspend, sema.StatusSuspend)
		set(hir.ModStatic, sema.StatusStatic)
	}
	switch k := decl.Kind.(type) {
	case *hir.PropertyDecl:
		if k.IsVar {
			flags |= sema.StatusIsVar
		}
		if k.Delegate != nil {
			flags |= sema.StatusDelegated
		}
	case *hir.BackingFieldDecl:
		if k.IsVar {
			flags |= sema.StatusIsVar
		}
	case *hir.ConstructorDecl:
		if class != nil {
			owner := class.decl.Modifiers
			if v, ok := memberscope.VisibilityOfModifiers(m); owner.Has(hir.ModSealed) && !(ok && v == sema.Private) {
				flags |= sema.StatusFromSealed
			}
			if owner.Has(hir.ModEnum) {
				flags |= sema.StatusFromEnum
			}
		}
	}
	return flags
}

// classSet is a concurrent set of classes.
type classSet struct{ m sync.Map }

func (s *classSet) Has(c sema.ClassSymbol) bool { _, ok := s.m.Load(c); return ok }
func (s *classSet) Add(c sema.ClassSymbol)      { s.m.Store(c, struct{}{}) }
