// Package resolver is the port of the session runtime and header phases of kestrel_resolve
// (session.rs, source_provider.rs, type_resolver.rs, scopes, phases): FIR source sessions over
// the HIR with their composite symbol providers, the TypeEnv backed by symbols and the header
// phases (IMPORTS, SUPERTYPES, SEALED_CLASS_INHERITORS, TYPES, annotations, STATUS).
package resolver

// Port of source_provider.rs: the FirProvider / FirSymbolProvider of one source session. It
// allocates symbols for every declaration of the HIR files (classes, type aliases, members,
// type parameters, value parameters and accessors) and answers class id and top-level
// callable lookups.

import (
	"fmt"

	"github.com/agatan/kestrel/internal/hir"
	"github.com/agatan/kestrel/internal/sema"
)

// DeclSymbolKind tags a DeclSymbol.
type DeclSymbolKind uint8

const (
	DeclNone DeclSymbolKind = iota
	DeclClass
	DeclCallable
	DeclTypeParameter
)

// DeclSymbol is the symbol of a declaration.
type DeclSymbol struct {
	Kind     DeclSymbolKind
	Class    sema.ClassSymbol
	Callable sema.CallableSymbol
	Param    sema.TypeParamId
}

// FileSymbols are the symbols of a file's declarations by declaration id.
type FileSymbols struct {
	DeclSymbols []DeclSymbol
}

// Get is the symbol of decl (Kind DeclNone: none).
func (f *FileSymbols) Get(decl sema.DeclId) DeclSymbol {
	if i := decl.Idx(); i >= 0 && i < len(f.DeclSymbols) {
		return f.DeclSymbols[i]
	}
	return DeclSymbol{}
}

type packageAndName struct {
	pkg  sema.FqName
	name sema.Name
}

// SourceProvider is the symbol provider of one source session's Kotlin files.
type SourceProvider struct {
	Session               sema.SessionId
	Files                 []*hir.File
	FileSymbols           []FileSymbols
	classes               map[sema.ClassId]sema.ClassSymbol
	redeclaredClassifiers map[sema.ClassId][]sema.ClassSymbol
	topLevel              map[packageAndName][]sema.CallableSymbol
	packages              map[sema.FqName]bool
}

func NewSourceProvider(session sema.SessionId, files []*hir.File) *SourceProvider {
	p := &SourceProvider{Session: session, FileSymbols: make([]FileSymbols, 0, len(files)), classes: map[sema.ClassId]sema.ClassSymbol{},
		redeclaredClassifiers: map[sema.ClassId][]sema.ClassSymbol{}, topLevel: map[packageAndName][]sema.CallableSymbol{}, packages: map[sema.FqName]bool{}}
	for _, f := range files {
		p.FileSymbols = append(p.FileSymbols, p.registerFile(f))
	}
	p.Files = files
	return p
}

func (p *SourceProvider) registerFile(file *hir.File) FileSymbols {
	syms := FileSymbols{DeclSymbols: make([]DeclSymbol, len(file.Arena.Decls))}
	for pkg, ok := file.Package, true; ok; pkg, ok = pkg.Parent() {
		if p.packages[pkg] {
			break
		}
		p.packages[pkg] = true
	}
	for _, d := range file.Declarations {
		decl := file.Arena.Decl(d)
		switch decl.Kind.(type) {
		case *hir.ClassDecl, *hir.TypeAliasDecl:
			p.registerClassifier(file, d, &syms)
		case *hir.FunctionDecl, *hir.PropertyDecl:
			sym := p.registerCallable(file, d, sema.TopLevelCallableId(file.Package, decl.Name), &syms)
			k := packageAndName{file.Package, decl.Name}
			p.topLevel[k] = append(p.topLevel[k], sym)
		}
	}
	return syms
}

func (p *SourceProvider) registerClassId(id sema.ClassId, sym sema.ClassSymbol) {
	old, ok := p.classes[id]
	if !ok {
		p.classes[id] = sym
		return
	}
	all := p.redeclaredClassifiers[id]
	if len(all) == 0 {
		all = append(all, old)
	}
	p.redeclaredClassifiers[id] = append(all, sym)
}

// ClassifierRedeclarations are all classifiers declared with id when there is more than one.
func (p *SourceProvider) ClassifierRedeclarations(id sema.ClassId) []sema.ClassSymbol {
	return p.redeclaredClassifiers[id]
}

func (p *SourceProvider) origin(file sema.FileId, decl sema.DeclId) sema.Origin {
	return sema.Origin{Kind: sema.OriginSource, Session: p.Session, File: file, Decl: decl}
}

func (p *SourceProvider) allocTypeParams(file *hir.File, params []sema.DeclId, syms *FileSymbols) []sema.TypeParamId {
	out := make([]sema.TypeParamId, len(params))
	for i, tp := range params {
		decl := file.Arena.Decl(tp)
		t, ok := decl.Kind.(*hir.TypeParameterDecl)
		if !ok {
			panic(fmt.Sprintf("resolver: type parameter list contains %T", decl.Kind))
		}
		id := sema.AllocTypeParam(decl.Name, t.Variance, t.IsReified)
		syms.DeclSymbols[tp.Idx()] = DeclSymbol{Kind: DeclTypeParameter, Param: id}
		out[i] = id
	}
	return out
}

func setOwner(params []sema.TypeParamId, owner sema.TypeParamOwner) {
	for _, p := range params {
		if !p.Data().Owner.Set(owner) {
			panic("resolver: type parameter owner set twice")
		}
	}
}

func (p *SourceProvider) outerTypeParameters(refs []hir.DeclRef, syms *FileSymbols, dst []sema.TypeParamId) []sema.TypeParamId {
	for _, r := range refs {
		s := syms.Get(r.Id)
		if s.Kind != DeclTypeParameter {
			panic(fmt.Sprintf("resolver: outer type parameter %v resolved to %+v", r.Id, s))
		}
		dst = append(dst, s.Param)
	}
	return dst
}

func (p *SourceProvider) registerClassifier(file *hir.File, d sema.DeclId, syms *FileSymbols) sema.ClassSymbol {
	decl := file.Arena.Decl(d)
	switch c := decl.Kind.(type) {
	case *hir.ClassDecl:
		own := p.allocTypeParams(file, c.TypeParameters, syms)
		tps := p.outerTypeParameters(c.OuterTypeParameters, syms, own[:len(own):len(own)])
		var companion sema.Name
		if c.Companion != 0 {
			companion = file.Arena.Decl(c.Companion).Name
		}
		sym := sema.AllocClass(c.ClassId, p.origin(file.Id, d), sema.ClassLikeKind{Tag: sema.LikeClass, Class: c.ClassKind}, tps, func(cd *sema.ClassData) {
			cd.Companion = companion
		})
		setOwner(own, sema.TypeParamOwner{Kind: sema.OwnerClass, Class: sym})
		syms.DeclSymbols[d.Idx()] = DeclSymbol{Kind: DeclClass, Class: sym}
		p.registerClassId(c.ClassId, sym)
		members := &sema.ClassMembers{Callables: map[sema.Name][]sema.CallableSymbol{}, Classifiers: map[sema.Name]sema.ClassId{},
			ClassifierSymbols: map[sema.Name]sema.ClassSymbol{}}
		for _, m := range c.Declarations {
			md := file.Arena.Decl(m)
			switch k := md.Kind.(type) {
			case *hir.ClassDecl:
				members.ClassifierSymbols[md.Name] = p.registerClassifier(file, m, syms)
				members.Classifiers[md.Name] = k.ClassId
			case *hir.TypeAliasDecl:
				nested := c.ClassId.Nested(md.Name)
				members.ClassifierSymbols[md.Name] = p.registerClassifierWithId(file, m, nested, syms)
				members.Classifiers[md.Name] = nested
			case *hir.ConstructorDecl:
				members.Constructors = append(members.Constructors, p.registerCallable(file, m, sema.MemberCallableId(c.ClassId, md.Name), syms))
			case *hir.FunctionDecl, *hir.PropertyDecl:
				s := p.registerCallable(file, m, sema.MemberCallableId(c.ClassId, md.Name), syms)
				members.Callables[md.Name] = append(members.Callables[md.Name], s)
			case *hir.EnumEntryDecl:
				s := p.registerCallable(file, m, sema.MemberCallableId(c.ClassId, md.Name), syms)
				members.EnumEntries = append(members.EnumEntries, s)
				members.Callables[md.Name] = append(members.Callables[md.Name], s)
			}
		}
		if !sym.Data().Members.Set(members) {
			panic("resolver: members set twice")
		}
		return sym
	case *hir.TypeAliasDecl:
		return p.registerClassifierWithId(file, d, sema.TopLevelClassId(file.Package, decl.Name), syms)
	}
	panic(fmt.Sprintf("resolver: not a classifier: %T", decl.Kind))
}

func (p *SourceProvider) registerClassifierWithId(file *hir.File, d sema.DeclId, id sema.ClassId, syms *FileSymbols) sema.ClassSymbol {
	decl := file.Arena.Decl(d)
	ta, ok := decl.Kind.(*hir.TypeAliasDecl)
	if !ok {
		return p.registerClassifier(file, d, syms)
	}
	own := p.allocTypeParams(file, ta.TypeParameters, syms)
	all := p.outerTypeParameters(ta.OuterTypeParameters, syms, own[:len(own):len(own)])
	sym := sema.AllocClass(id, p.origin(file.Id, d), sema.ClassLikeKind{Tag: sema.LikeTypeAlias}, all, nil)
	setOwner(own, sema.TypeParamOwner{Kind: sema.OwnerTypeAlias, Class: sym})
	syms.DeclSymbols[d.Idx()] = DeclSymbol{Kind: DeclClass, Class: sym}
	p.registerClassId(id, sym)
	return sym
}

func (p *SourceProvider) registerCallable(file *hir.File, d sema.DeclId, id sema.CallableId, syms *FileSymbols) sema.CallableSymbol {
	decl := file.Arena.Decl(d)
	var kind sema.CallableKind
	var tps, params []sema.DeclId
	var accessors *sema.PropertyAccessors
	switch k := decl.Kind.(type) {
	case *hir.FunctionDecl:
		kind, tps = sema.CallableFunction, k.TypeParameters
		params = append(append(params, k.ContextParameters...), k.ValueParameters...)
	case *hir.PropertyDecl:
		kind, tps = sema.CallableProperty, k.TypeParameters
		params = k.ContextParameters
		accessors = &sema.PropertyAccessors{}
	case *hir.ConstructorDecl:
		kind, tps = sema.CallableConstructor, k.TypeParameters
		params = append(append(params, k.ContextParameters...), k.ValueParameters...)
	case *hir.EnumEntryDecl:
		kind = sema.CallableEnumEntry
	default:
		panic(fmt.Sprintf("resolver: not a callable: %T", decl.Kind))
	}
	typeParams := p.allocTypeParams(file, tps, syms)
	if pd, ok := decl.Kind.(*hir.PropertyDecl); ok {
		if pd.Getter != 0 {
			accessors.Getter = p.registerAccessor(file, pd.Getter, id, "get", sema.CallablePropertyAccessor, syms)
		}
		if pd.Setter != 0 {
			accessors.Setter = p.registerAccessor(file, pd.Setter, id, "set", sema.CallablePropertyAccessor, syms)
		}
		if pd.BackingField != 0 {
			accessors.BackingField = p.registerAccessor(file, pd.BackingField, id, "", sema.CallableField, syms)
		}
	}
	p.registerValueParameters(file, params, syms)
	sym := sema.AllocCallable(kind, id, p.origin(file.Id, d), func(cd *sema.CallableData) {
		cd.TypeParameters = typeParams
		if accessors != nil {
			cd.Accessors.Set(*accessors)
		}
	})
	setOwner(typeParams, sema.TypeParamOwner{Kind: sema.OwnerCallable, Callable: sym})
	syms.DeclSymbols[d.Idx()] = DeclSymbol{Kind: DeclCallable, Callable: sym}
	return sym
}

func (p *SourceProvider) registerValueParameters(file *hir.File, params []sema.DeclId, syms *FileSymbols) {
	for _, d := range params {
		name := file.Arena.Decl(d).Name
		sym := sema.AllocCallable(sema.CallableValueParameter, sema.TopLevelCallableId(sema.FqRoot, name), p.origin(file.Id, d), nil)
		syms.DeclSymbols[d.Idx()] = DeclSymbol{Kind: DeclCallable, Callable: sym}
	}
}

func (p *SourceProvider) registerAccessor(file *hir.File, d sema.DeclId, property sema.CallableId, prefix string, kind sema.CallableKind, syms *FileSymbols) sema.CallableSymbol {
	name := property.Name
	if prefix != "" {
		name = sema.NewName("<" + prefix + "-" + property.Name.String() + ">")
	}
	if a, ok := file.Arena.Decl(d).Kind.(*hir.AccessorDecl); ok {
		p.registerValueParameters(file, a.ValueParameters, syms)
	}
	id := property
	id.Name = name
	sym := sema.AllocCallable(kind, id, p.origin(file.Id, d), nil)
	syms.DeclSymbols[d.Idx()] = DeclSymbol{Kind: DeclCallable, Callable: sym}
	return sym
}

func (p *SourceProvider) ClassCount() int { return len(p.classes) }

func (p *SourceProvider) ClassLike(id sema.ClassId) (sema.ClassSymbol, bool) {
	s, ok := p.classes[id]
	return s, ok
}

func (p *SourceProvider) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	c, ok := p.classes[id]
	if !ok {
		return nil, false
	}
	as, _ := c.Data().Annotations.Get()
	return as, true
}

func (p *SourceProvider) TopLevelCallables(dst []sema.CallableSymbol, pkg sema.FqName, name sema.Name) []sema.CallableSymbol {
	return append(dst, p.topLevel[packageAndName{pkg, name}]...)
}

func (p *SourceProvider) HasPackage(pkg sema.FqName) bool { return p.packages[pkg] }

func (p *SourceProvider) JdkModuleOfPackage(uint32, string) (string, bool, bool) {
	return "", false, false
}
