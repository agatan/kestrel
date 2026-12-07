package java

// Port of crates/kestrel_java/src/source/mod.rs and the source half of session.rs: the Java source
// producer of the Java model (upstream compiler/java-direct: model/*OverAst.kt,
// JavaClassFinderOverAstImpl, JavaPackageIndexer, Kotlin project, Apache License 2.0), over
// this package's own syntax tree; models are built eagerly per class.

import (
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/java/syntax"
	"github.com/agatan/kestrel/internal/sema"
)

// SourceFile is a Java source file of the module; Text is read from Path on first use when
// nil.
type SourceFile struct {
	Path string
	Text *string
}

// imports are JavaImports (java-direct JavaImportResolver); first occurrence wins.
type imports struct {
	simple       map[sema.Name]sema.FqName
	staticSingle map[sema.Name]sema.FqName
	typeStar     []sema.FqName
	staticStar   []sema.FqName
	modules      []string
}

// ParsedFile is a parsed Java source file.
type ParsedFile struct {
	File SourceFileId
	// Text is what the spans refer to (after Unicode escape translation, JLS 3.3).
	Text    string
	Unit    *syntax.CompilationUnit
	Package sema.FqName
	imports imports
}

func identsFq(ids []syntax.Ident) sema.FqName {
	f := sema.FqRoot
	for _, i := range ids {
		f = f.Child(i.Name)
	}
	return f
}

func namesFq(ns []sema.Name) sema.FqName {
	f := sema.FqRoot
	for _, n := range ns {
		f = f.Child(n)
	}
	return f
}

// ParseFile parses a Java source text.
func ParseFile(file SourceFileId, text string) *ParsedFile {
	t, escapeErrors, translated := syntax.TranslateUnicodeEscapes(text)
	if translated {
		text = t
	}
	u := syntax.ParseCompilationUnit(text)
	for _, e := range escapeErrors {
		u.Errors = append(u.Errors, syntax.ParseError{Offset: e.Offset, Message: e.Message})
	}
	p := &ParsedFile{File: file, Text: text, Unit: u, Package: sema.FqRoot,
		imports: imports{simple: map[sema.Name]sema.FqName{}, staticSingle: map[sema.Name]sema.FqName{}}}
	if u.Package != nil {
		p.Package = identsFq(u.Package.Name)
	}
	for _, i := range u.Imports {
		fq := identsFq(i.Name)
		switch {
		case i.Kind == syntax.ImportType && !i.OnDemand:
			if _, ok := p.imports.simple[fq.ShortName()]; !ok {
				p.imports.simple[fq.ShortName()] = fq
			}
		case i.Kind == syntax.ImportType:
			p.imports.typeStar = append(p.imports.typeStar, fq)
		case i.Kind == syntax.ImportStatic && !i.OnDemand:
			if _, ok := p.imports.staticSingle[fq.ShortName()]; !ok {
				p.imports.staticSingle[fq.ShortName()] = fq
			}
		case i.Kind == syntax.ImportStatic:
			p.imports.staticStar = append(p.imports.staticStar, fq)
		default:
			p.imports.modules = append(p.imports.modules, fq.String())
		}
	}
	return p
}

func (p *ParsedFile) topLevelType(name sema.Name) *syntax.TypeDecl {
	for _, t := range p.Unit.Types {
		if t.Name.Name == name {
			return t
		}
	}
	return nil
}

// sourceClassRef is a class declared in a source file: the file, its declaration and the
// enclosing class's reference.
type sourceClassRef struct {
	file  *ParsedFile
	decl  *syntax.TypeDecl
	outer *sourceClassRef
	id    sema.ClassId
	// shape is sourceClassShape's result, computed on first use (guarded by Session.mu).
	shape *ClassShape
}

func findSourceClass(file *ParsedFile, relative []sema.Name) *sourceClassRef {
	decl := file.topLevelType(relative[0])
	if decl == nil {
		return nil
	}
	r := &sourceClassRef{file: file, decl: decl, id: sema.TopLevelClassId(file.Package, relative[0])}
	for _, n := range relative[1:] {
		if r = r.nested(n); r == nil {
			return nil
		}
	}
	return r
}

func (r *sourceClassRef) nested(name sema.Name) *sourceClassRef {
	d := r.decl.NestedType(name)
	if d == nil {
		return nil
	}
	return &sourceClassRef{file: r.file, decl: d, outer: r, id: r.id.Nested(name)}
}

// ---------------------------------------------------------------------------- source set

type parsedSlot struct {
	once sync.Once
	file *ParsedFile
	err  error
	// text is the file's text read by the index scan, kept for the parse (read once).
	text    string
	hasText bool
}

type sourceIndex struct {
	// classes: package -> top-level class name -> files declaring it (in input order).
	classes map[sema.FqName]map[sema.Name][]uint32
	// packages with sources, and all their ancestors.
	packages map[sema.FqName]struct{}
}

type sourceSet struct {
	files []SourceFile
	// byFileName: see Session.FindingSourceClassesByFileName.
	byFileName bool
	parsed     []parsedSlot
	idxOnce    sync.Once
	idx        *sourceIndex
	idxErr     error
}

func newSourceSet(files []SourceFile) *sourceSet {
	return &sourceSet{files: files, parsed: make([]parsedSlot, len(files))}
}

func (s *sourceSet) text(i int) (string, error) {
	f := &s.files[i]
	if f.Text != nil {
		return *f.Text, nil
	}
	b, err := os.ReadFile(f.Path)
	if err != nil {
		return "", &IoError{Path: f.Path, Err: err}
	}
	if !utf8.Valid(b) {
		return "", &IoError{Path: f.Path, Err: errors.New("stream did not contain valid UTF-8")}
	}
	return string(b), nil
}

func (s *sourceSet) parse(i int) (*ParsedFile, error) {
	slot := &s.parsed[i]
	// The index scan reads every file and keeps the texts for their parse; it runs first
	// (sync.Once orders it before this parse). An index failure (another file unreadable) is
	// reported by the index queries; this file is then read here.
	_, _ = s.index()
	slot.once.Do(func() {
		t := slot.text
		if !slot.hasText {
			var err error
			if t, err = s.text(i); err != nil {
				slot.err = err
				return
			}
		}
		slot.text, slot.hasText = "", false
		slot.file = ParseFile(SourceFileId(i), t)
	})
	return slot.file, slot.err
}

// index scans every file lexer-only. The files are read and lexed in parallel (pure work that
// waits for nothing, so it is safe inside the sync.Once) and merged in file order, as a
// sequential scan would.
func (s *sourceSet) index() (*sourceIndex, error) {
	s.idxOnce.Do(func() {
		type fileInfo struct {
			text  string
			pkg   sema.FqName
			names []sema.Name
			err   error
		}
		infos := make([]fileInfo, len(s.files))
		var next atomic.Int64
		var wg sync.WaitGroup
		for range min(runtime.GOMAXPROCS(0), max(len(s.files), 1)) {
			wg.Go(func() {
				var tokens []syntax.Token
				for {
					i := int(next.Add(1) - 1)
					if i >= len(s.files) {
						return
					}
					x := &infos[i]
					if x.text, x.err = s.text(i); x.err == nil {
						x.pkg, x.names, tokens = lightweightFileInfo(x.text, tokens)
					}
				}
			})
		}
		wg.Wait()
		idx := &sourceIndex{classes: map[sema.FqName]map[sema.Name][]uint32{}, packages: map[sema.FqName]struct{}{}}
		for i := range s.files {
			x := &infos[i]
			if x.err != nil {
				s.idxErr = &IoError{Path: "<java sources>", Err: x.err}
				return
			}
			if s.files[i].Text == nil {
				s.parsed[i].text, s.parsed[i].hasText = x.text, true
			}
			pkg, names := x.pkg, x.names
			for p, ok := pkg, true; ok; p, ok = p.Parent() {
				if _, seen := idx.packages[p]; seen {
					break
				}
				idx.packages[p] = struct{}{}
			}
			stem := strings.TrimSuffix(filepath.Base(s.files[i].Path), filepath.Ext(s.files[i].Path))
			byName := idx.classes[pkg]
			if byName == nil {
				byName = map[sema.Name][]uint32{}
				idx.classes[pkg] = byName
			}
			for _, n := range names {
				if !s.byFileName || stem == n.String() {
					byName[n] = append(byName[n], uint32(i))
				}
			}
		}
		s.idx = idx
	})
	return s.idx, s.idxErr
}

// lightweightFileInfo is java-direct's extractFileInfoLightweight: package and top-level type
// names from tokens only. buf is a token buffer to reuse (returned grown).
func lightweightFileInfo(text string, buf []syntax.Token) (sema.FqName, []sema.Name, []syntax.Token) {
	// Malformed escapes are reported by ParseFile; only the names matter here.
	if t, _, ok := syntax.TranslateUnicodeEscapes(text); ok {
		text = t
	}
	toks := syntax.LexAppend(buf, text).Tokens
	tokText := func(i int) string { return text[toks[i].Start:toks[i].End] }
	pkg := sema.FqRoot
	var names []sema.Name
	braces, parens := 0, 0
	for i := 0; i < len(toks); {
		t := &toks[i]
		switch t.Kind {
		case syntax.TLBrace:
			braces++
		case syntax.TRBrace:
			braces = max(braces-1, 0)
		case syntax.TLParen:
			parens++
		case syntax.TRParen:
			parens = max(parens-1, 0)
		}
		if braces == 0 && parens == 0 {
			if t.Keyword == syntax.KwPackage && len(names) == 0 {
				p := sema.FqRoot
				i++
				for i < len(toks) && (toks[i].Kind == syntax.TIdentifier || toks[i].Kind == syntax.TDot) {
					if toks[i].Kind == syntax.TIdentifier {
						p = p.Child(sema.NewName(tokText(i)))
					}
					i++
				}
				pkg = p
				continue
			}
			isTypeKeyword := t.Keyword == syntax.KwClass || t.Keyword == syntax.KwInterface || t.Keyword == syntax.KwEnum ||
				(t.Kind == syntax.TIdentifier && tokText(i) == "record")
			// `X.class` in a top-level annotation argument is inside parentheses already.
			if isTypeKeyword && i+1 < len(toks) && toks[i+1].Kind == syntax.TIdentifier {
				names = append(names, sema.NewName(tokText(i+1)))
				i += 2
				continue
			}
		}
		i++
	}
	return pkg, names, toks
}

// FindingSourceClassesByFileName finds a top-level source class through the file named after
// it only, as kotlinc finds the classes of a Java source root (KotlinCliJavaFileManager looks
// for `<Name>.java` in the package directory): a class declared in a file of another name then
// does not exist (KT-4455). Without it every declared class is found, as by javac. Call it
// before the first query.
func (s *Session) FindingSourceClassesByFileName() *Session {
	s.src.byFileName = true
	return s
}

// sourceClass is the source declaration of class id (nil: none), memoized per session.
func (s *Session) sourceClass(id sema.ClassId) (*sourceClassRef, error) {
	if len(s.src.files) == 0 {
		return nil, nil
	}
	s.mu.RLock()
	r, ok := s.sourceRefs[id]
	s.mu.RUnlock()
	if ok {
		return r, nil
	}
	idx, err := s.src.index()
	if err != nil {
		return nil, err
	}
	if files := idx.classes[id.Package()][id.Relative().FirstSegment()]; len(files) > 0 {
		rel := id.Relative().Segments()
		for _, f := range files {
			p, err := s.src.parse(int(f))
			if err != nil {
				return nil, err
			}
			if r = findSourceClass(p, rel); r != nil {
				break
			}
		}
	}
	s.mu.Lock()
	if old, ok := s.sourceRefs[id]; ok {
		r = old
	} else {
		s.sourceRefs[id] = r
	}
	s.mu.Unlock()
	return r, nil
}

// sourceClassIfIndexed is source_class_in_index && source_class.
func (s *Session) sourceClassIfIndexed(id sema.ClassId) (*sourceClassRef, error) {
	if len(s.src.files) == 0 {
		return nil, nil
	}
	idx, err := s.src.index()
	if err != nil {
		return nil, err
	}
	if _, ok := idx.classes[id.Package()][id.Relative().FirstSegment()]; !ok {
		return nil, nil
	}
	return s.sourceClass(id)
}

// SourceClassNamesInPackage are the top-level Java source class names of a package
// (knownClassNamesInPackage, source part), sorted.
func (s *Session) SourceClassNamesInPackage(fq sema.FqName) ([]sema.Name, error) {
	idx, err := s.src.index()
	if err != nil {
		return nil, err
	}
	var out []sema.Name
	for n := range idx.classes[fq] {
		out = append(out, n)
	}
	slices.SortFunc(out, func(a, b sema.Name) int { return strings.Compare(a.String(), b.String()) })
	return out, nil
}

// SourceTopLevelClasses are all top-level Java source classes, sorted by name.
func (s *Session) SourceTopLevelClasses() ([]sema.ClassId, error) {
	idx, err := s.src.index()
	if err != nil {
		return nil, err
	}
	var out []sema.ClassId
	for p, names := range idx.classes {
		for n := range names {
			out = append(out, sema.TopLevelClassId(p, n))
		}
	}
	slices.SortFunc(out, func(a, b sema.ClassId) int { return strings.Compare(a.String(), b.String()) })
	return out, nil
}

// SourcePackageAnnotations are the annotations of a package declared in sources
// (package-info.java), resolved in that file; nil without such a source.
func (s *Session) SourcePackageAnnotations(fq sema.FqName) ([]Annotation, error) {
	for i := range s.src.files {
		if filepath.Base(s.src.files[i].Path) != "package-info.java" {
			continue
		}
		p, err := s.src.parse(i)
		if err != nil {
			return nil, err
		}
		if p.Package != fq || p.Unit.Package == nil {
			continue
		}
		return (&resolver{s: s}).annotations(fileScope(p), p.Unit.Package.Annotations)
	}
	return nil, nil
}

// ParsedSourceFile is a parsed source file (for diagnostics).
func (s *Session) ParsedSourceFile(file SourceFileId) (*ParsedFile, error) {
	return s.src.parse(int(file))
}

func (s *Session) SourceFileCount() int { return len(s.src.files) }

// ---------------------------------------------------------------------------- class shapes

// classIsStatic is JavaClassOverAst.isStatic.
func classIsStatic(decl, outer *syntax.TypeDecl) bool {
	if decl.Modifiers.Has(syntax.ModStatic) {
		return true
	}
	if outer == nil {
		return false
	}
	switch decl.Kind {
	case syntax.DeclInterface, syntax.DeclAnnotation, syntax.DeclEnum, syntax.DeclRecord:
		return true
	}
	return outer.IsInterface()
}

// classVisibility is JavaClassOverAst.visibility.
func classVisibility(decl, outer *syntax.TypeDecl, isStatic bool) Visibility {
	m := &decl.Modifiers
	switch {
	case (outer != nil && outer.IsInterface()) || m.Has(syntax.ModPublic):
		return VisPublic
	case m.Has(syntax.ModProtected):
		if isStatic {
			return VisProtectedStatic
		}
		return VisProtectedAndPackage
	case m.Has(syntax.ModPrivate):
		return VisPrivate
	}
	return VisPackage
}

func (r *sourceClassRef) outerDecl() *syntax.TypeDecl {
	if r.outer == nil {
		return nil
	}
	return r.outer.decl
}

func sourceClassShape(r *sourceClassRef) *ClassShape {
	isStatic := classIsStatic(r.decl, r.outerDecl())
	sh := &ClassShape{IsStatic: isStatic, IsInterface: r.decl.IsInterface(), Visibility: classVisibility(r.decl, r.outerDecl(), isStatic)}
	for _, tp := range r.decl.TypeParameters {
		sh.TypeParameters = append(sh.TypeParameters, tp.Name.Name)
	}
	return sh
}

func sourceDeclaresField(r *sourceClassRef, name sema.Name) bool {
	for _, m := range r.decl.Members {
		if (m.Field != nil && m.Field.Name.Name == name) || (m.EnumConstant != nil && m.EnumConstant.Name.Name == name) {
			return true
		}
	}
	return false
}

// methodIsAbstract is JavaMethodOverAst.isAbstract.
func methodIsAbstract(m *syntax.MethodDecl, inInterface bool) bool {
	mm := &m.Modifiers
	return mm.Has(syntax.ModAbstract) || (inInterface && !mm.Has(syntax.ModDefault) && !mm.Has(syntax.ModStatic) && !mm.Has(syntax.ModPrivate))
}

// memberVisibility is JavaMemberOverAst.visibility (methods, record components).
func memberVisibility(m *syntax.Modifiers, inInterface bool) Visibility {
	switch {
	case m.Has(syntax.ModPrivate):
		return VisPrivate
	case inInterface || m.Has(syntax.ModPublic):
		return VisPublic
	case m.Has(syntax.ModProtected):
		if m.Has(syntax.ModStatic) {
			return VisProtectedStatic
		}
		return VisProtectedAndPackage
	}
	return VisPackage
}

var (
	fqJavaLang          = sema.ParseFqName("java.lang")
	javaLangObject      = javaLang("Object")
	javaLangEnum        = javaLang("Enum")
	javaLangRecord      = javaLang("Record")
	javaLangString      = javaLang("String")
	annotationInterface = sema.ParseClassId("java/lang/annotation/Annotation")
)

func javaLang(name string) sema.ClassId { return sema.TopLevelClassId(fqJavaLang, sema.NewName(name)) }

// ---------------------------------------------------------------------------- resolver

type constantKey struct {
	id   sema.ClassId
	name sema.Name
}

// resolver carries the cycle guards of one query (java-direct's cycleGuardedSupertypeWalk; the
// Rust session keeps them thread-local): every source query of a Session starts one, and the
// nested queries it makes share it.
type resolver struct {
	s                 *Session
	supertypesPending []sema.ClassId
	constantsPending  map[constantKey]struct{}
	// cycleHits counts constant lookups cut by constantsPending: a value computed while it
	// grew depends on where the cycle was entered and is not memoized.
	cycleHits int
}

func (rs *resolver) findClass(id sema.ClassId) (*Class, error) {
	s := rs.s
	s.mu.RLock()
	c, ok := s.classes[id]
	s.mu.RUnlock()
	if ok {
		return c, nil
	}
	r, err := s.sourceClass(id)
	if err != nil {
		return nil, err
	}
	var built *Class
	if r != nil {
		if built, err = rs.buildSourceClass(r); err != nil {
			return nil, err
		}
	} else {
		e, err := s.binaryEntry(id)
		if err != nil || e == nil {
			return nil, err
		}
		if s.isBinaryOnly() {
			built, err = s.binaryModel(id, e)
		} else {
			built, err = s.buildBinary(s, e)
		}
		if err != nil {
			return nil, err
		}
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if c, ok := s.classes[id]; ok {
		return c, nil
	}
	s.classes[id] = built
	return built, nil
}

// supertypes: ok false for an unknown class or a supertype computation in progress (cycle).
func (rs *resolver) supertypes(id sema.ClassId) ([]ClassifierType, bool, error) {
	s := rs.s
	r, err := s.sourceClassIfIndexed(id)
	if err != nil {
		return nil, false, err
	}
	if r != nil {
		s.mu.RLock()
		st, ok := s.sourceSupertypes[id]
		s.mu.RUnlock()
		if ok {
			return st, true, nil
		}
		if slices.Contains(rs.supertypesPending, id) {
			return nil, false, nil
		}
		rs.supertypesPending = append(rs.supertypesPending, id)
		st, err := rs.computeSupertypes(r)
		rs.supertypesPending = slices.DeleteFunc(rs.supertypesPending, func(x sema.ClassId) bool { return x == id })
		if err != nil {
			return nil, false, err
		}
		s.mu.Lock()
		defer s.mu.Unlock()
		if old, ok := s.sourceSupertypes[id]; ok {
			return old, true, nil
		}
		s.sourceSupertypes[id] = st
		return st, true, nil
	}
	if s.external != nil && s.external.ClassExists(id) {
		st, ok := s.external.Supertypes(id)
		return st, ok, nil
	}
	c, err := rs.findClass(id)
	if err != nil || c == nil {
		return nil, false, err
	}
	return c.Supertypes, true, nil
}

func (rs *resolver) isTypeUseAnnotation(id sema.ClassId) (bool, error) {
	s := rs.s
	s.mu.RLock()
	b, ok := s.typeUse[id]
	s.mu.RUnlock()
	if ok {
		return b, nil
	}
	// Only the class's own annotations are needed: building the whole model could recurse
	// (an annotation interface whose elements are annotated with itself).
	var result bool
	r, err := s.sourceClass(id)
	if err != nil {
		return false, err
	}
	switch {
	case r != nil:
		as, err := rs.annotations(classResolutionScope(r), r.decl.Modifiers.Annotations)
		if err != nil {
			return false, err
		}
		result = hasTypeUseTarget(as)
	case s.external != nil && s.external.ClassExists(id):
		result = s.external.IsTypeUseAnnotation(id)
	default:
		c, err := rs.findClass(id)
		if err != nil {
			return false, err
		}
		result = c != nil && hasTypeUseTarget(c.Annotations)
	}
	s.mu.Lock()
	s.typeUse[id] = result
	s.mu.Unlock()
	return result, nil
}

func (rs *resolver) constantValue(id sema.ClassId, name sema.Name) (*Constant, error) {
	s := rs.s
	r, err := s.sourceClassIfIndexed(id)
	if err != nil {
		return nil, err
	}
	if r != nil {
		k := constantKey{id, name}
		s.mu.RLock()
		v, ok := s.sourceConstants[k]
		s.mu.RUnlock()
		if ok {
			return v, nil
		}
		if _, ok := rs.constantsPending[k]; ok {
			rs.cycleHits++
			return nil, nil
		}
		if rs.constantsPending == nil {
			rs.constantsPending = map[constantKey]struct{}{}
		}
		rs.constantsPending[k] = struct{}{}
		hits := rs.cycleHits
		v, err := rs.fieldConstantValue(r, name)
		delete(rs.constantsPending, k)
		if err != nil {
			return nil, err
		}
		// Memoized, a DAG of constants (`B = A + A; C = B + B; ...`) is folded once per node.
		if rs.cycleHits == hits {
			s.mu.Lock()
			s.sourceConstants[k] = v
			s.mu.Unlock()
		}
		return v, nil
	}
	if s.external != nil && s.external.ClassExists(id) {
		return s.external.ConstantValue(id, name), nil
	}
	c, err := rs.findClass(id)
	if err != nil || c == nil {
		return nil, err
	}
	for i := range c.Fields {
		if c.Fields[i].Name == name {
			return c.Fields[i].InitializerValue, nil
		}
	}
	return nil, nil
}

// directSupertypeIds is directSupertypeClassIds, memoized (only complete answers are cached).
func (rs *resolver) directSupertypeIds(id sema.ClassId) ([]sema.ClassId, error) {
	s := rs.s
	s.mu.RLock()
	ids, ok := s.supertypeIds[id]
	s.mu.RUnlock()
	if ok {
		return ids, nil
	}
	classIds := func(sts []ClassifierType) ([]sema.ClassId, bool) {
		out := make([]sema.ClassId, 0, len(sts))
		for i := range sts {
			if sts[i].Classifier.Kind != ClassifierClass {
				return nil, false
			}
			out = append(out, sts[i].Classifier.Class)
		}
		return out, true
	}
	r, err := s.sourceClassIfIndexed(id)
	if err != nil {
		return nil, err
	}
	switch {
	case r != nil:
		sts, known, err := rs.supertypes(id)
		if err != nil {
			return nil, err
		}
		if known {
			ids, ok = classIds(sts)
		}
	case s.external != nil && s.external.ClassExists(id):
		if sts, known := s.external.Supertypes(id); known {
			ids, ok = classIds(sts)
		}
	default:
		e, err := s.binaryEntry(id)
		if err != nil {
			return nil, err
		}
		if e != nil {
			ids, ok = e.shared.header.directSupertypeIds, true
		}
	}
	if !ok {
		return nil, nil
	}
	s.mu.Lock()
	s.supertypeIds[id] = ids
	s.mu.Unlock()
	return ids, nil
}

// implicitSupertype is ImplicitSupertypeForJavaDirect / EnumSupertypeForJavaDirect: resolved
// by existence only.
func (rs *resolver) implicitSupertype(id sema.ClassId) (ClassifierType, error) {
	ok, err := rs.s.ClassExists(id)
	if err != nil {
		return ClassifierType{}, err
	}
	if ok {
		return ClassifierType{Classifier: Classifier{Kind: ClassifierClass, Class: id}}, nil
	}
	return ClassifierType{Classifier: Classifier{Kind: ClassifierUnresolved, Unresolved: id.FqName()}}, nil
}

// computeSupertypes is JavaClassOverAst.supertypes.
func (rs *resolver) computeSupertypes(r *sourceClassRef) ([]ClassifierType, error) {
	decl := r.decl
	scope := supertypeScope(r)
	var result []ClassifierType
	add := func(id sema.ClassId) error {
		t, err := rs.implicitSupertype(id)
		result = append(result, t)
		return err
	}
	var err error
	switch decl.Kind {
	case syntax.DeclEnum:
		if err = add(javaLangEnum); err == nil {
			self := ClassifierType{Classifier: Classifier{Kind: ClassifierClass, Class: r.id}}
			result[0].TypeArguments = []Type{{Kind: TypeClassifier, Classifier: &self}}
		}
	case syntax.DeclAnnotation:
		err = add(annotationInterface)
	case syntax.DeclRecord:
		err = add(javaLangRecord)
	}
	if err != nil {
		return nil, err
	}
	for i := range decl.Extends {
		t, err := rs.javaType(scope, &decl.Extends[i], nil)
		if err != nil {
			return nil, err
		}
		if t.Kind == TypeClassifier {
			result = append(result, *t.Classifier)
		}
	}
	if len(result) == 0 && !decl.IsInterface() && r.id != javaLangObject {
		if err := add(javaLangObject); err != nil {
			return nil, err
		}
	}
	for i := range decl.Implements {
		t, err := rs.javaType(scope, &decl.Implements[i], nil)
		if err != nil {
			return nil, err
		}
		if t.Kind == TypeClassifier {
			result = append(result, *t.Classifier)
		}
	}
	return result, nil
}

// supertypeRef is a supertype reference as written (implicit ones as class ids), for
// java-direct's syntactic directSupertypeRefNames walk.
type supertypeRef struct {
	implicit sema.ClassId
	written  *syntax.TypeAst
}

func supertypeRefs(decl *syntax.TypeDecl) []supertypeRef {
	var out []supertypeRef
	switch decl.Kind {
	case syntax.DeclEnum:
		out = append(out, supertypeRef{implicit: javaLangEnum})
	case syntax.DeclAnnotation:
		out = append(out, supertypeRef{implicit: annotationInterface})
	case syntax.DeclRecord:
		out = append(out, supertypeRef{implicit: javaLangRecord})
	}
	for i := range decl.Extends {
		out = append(out, supertypeRef{written: &decl.Extends[i]})
	}
	if len(out) == 0 && !decl.IsInterface() {
		out = append(out, supertypeRef{implicit: javaLangObject})
	}
	for i := range decl.Implements {
		out = append(out, supertypeRef{written: &decl.Implements[i]})
	}
	return out
}

// fieldConstantValue is JavaFieldOverAst.initializerValue for a field of class r (used across
// classes).
func (rs *resolver) fieldConstantValue(r *sourceClassRef, name sema.Name) (*Constant, error) {
	var field *syntax.FieldDecl
	for _, m := range r.decl.Members {
		if m.Field != nil && m.Field.Name.Name == name {
			field = m.Field
			break
		}
	}
	if field == nil {
		return nil, nil
	}
	scope := memberScope(r)
	t, err := rs.javaType(scope, &field.Type, nil)
	if err != nil {
		return nil, err
	}
	return rs.fieldInitializerValue(scope, field, r.decl.IsInterface(), &t)
}

func (rs *resolver) fieldInitializerValue(scope *scope, field *syntax.FieldDecl, inInterface bool, t *Type) (*Constant, error) {
	if field.Initializer == nil || !(inInterface || field.Modifiers.Has(syntax.ModFinal)) {
		return nil, nil
	}
	var prim PrimitiveType
	isString := false
	switch {
	case t.Kind == TypePrimitive && t.Primitive != PrimVoid:
		prim = t.Primitive
	case t.Kind == TypeClassifier && isStringClassifier(t.Classifier):
		isString = true
	default:
		return nil, nil
	}
	v, err := rs.evaluateConstant(scope, field.Initializer)
	if err != nil || v == nil {
		return nil, err
	}
	return coerceToFieldType(*v, prim, isString), nil
}

func isStringClassifier(c *ClassifierType) bool {
	switch c.Classifier.Kind {
	case ClassifierClass:
		return c.Classifier.Class == javaLangString
	case ClassifierUnresolved:
		s := c.Classifier.Unresolved.String()
		return s == "String" || s == "java.lang.String"
	}
	return false
}

func spanPtr(s syntax.Span) *SourceSpan { return &SourceSpan{s.Start, s.End} }

// buildSourceClass is JavaClassOverAst and its members.
func (rs *resolver) buildSourceClass(r *sourceClassRef) (*Class, error) {
	decl := r.decl
	outer := r.outerDecl()
	classScope := classResolutionScope(r)
	mScope := memberScope(r)
	isInterface := decl.IsInterface()
	isEnum := decl.Kind == syntax.DeclEnum
	isRecord := decl.Kind == syntax.DeclRecord
	isAnnotationType := decl.Kind == syntax.DeclAnnotation
	isValue := decl.Modifiers.Has(syntax.ModValue)
	anyAbstractMethod := false
	for _, m := range decl.Members {
		if m.Method != nil && m.Method.ReturnType != nil && methodIsAbstract(m.Method, isInterface) {
			anyAbstractMethod = true
			break
		}
	}
	isStatic := classIsStatic(decl, outer)
	c := &Class{
		ClassId: r.id,
		Origin:  Origin{IsSource: true, File: r.file.File, Span: SourceSpan{decl.Span.Start, decl.Span.End}},
		Modifiers: Modifiers{
			Visibility: classVisibility(decl, outer, isStatic),
			IsAbstract: decl.Modifiers.Has(syntax.ModAbstract) || isInterface || ((isAnnotationType || isEnum) && anyAbstractMethod),
			IsStatic:   isStatic,
			IsFinal:    (isEnum && !anyAbstractMethod) || isRecord || isValue || decl.Modifiers.Has(syntax.ModFinal),
		},
		IsDeprecatedInJavadoc: decl.Modifiers.DeprecatedDoc,
		IsInterface:           isInterface, IsAnnotationType: isAnnotationType, IsEnum: isEnum, IsRecord: isRecord, IsValue: isValue,
		IsSealed: decl.Modifiers.Has(syntax.ModSealed),
	}
	var err error
	if c.TypeParameters, err = rs.typeParameters(classScope, decl.TypeParameters, TypeParameterOwner{Kind: OwnerClass, Class: r.id}); err != nil {
		return nil, err
	}
	st, known, err := rs.supertypes(r.id)
	if err != nil {
		return nil, err
	}
	if !known {
		// Cycle: compute without the guard's cache (the class is its own ancestor).
		if st, err = rs.computeSupertypes(r); err != nil {
			return nil, err
		}
	}
	c.Supertypes = slices.Clone(st)
	if c.Annotations, err = rs.annotations(classScope, decl.Modifiers.Annotations); err != nil {
		return nil, err
	}
	switch {
	case decl.HasPermits:
		ss := supertypeScope(r)
		for i := range decl.Permits {
			t, err := rs.javaType(ss, &decl.Permits[i], nil)
			if err != nil {
				return nil, err
			}
			if t.Kind == TypeClassifier {
				c.PermittedTypes = append(c.PermittedTypes, *t.Classifier)
			}
		}
	case c.IsSealed:
		if c.PermittedTypes, err = rs.implicitPermittedTypes(r); err != nil {
			return nil, err
		}
	}

	for _, member := range decl.Members {
		switch {
		case member.Type != nil:
			c.InnerClassNames = append(c.InnerClassNames, member.Type.Name.Name)
		case member.EnumConstant != nil:
			ec := member.EnumConstant
			as, err := rs.annotations(mScope, ec.Modifiers.Annotations)
			if err != nil {
				return nil, err
			}
			self := ClassifierType{Classifier: Classifier{Kind: ClassifierClass, Class: r.id}}
			c.Fields = append(c.Fields, Field{
				Name: ec.Name.Name, Modifiers: Modifiers{Visibility: VisPublic, IsStatic: true, IsFinal: true},
				Annotations: as, IsDeprecatedInJavadoc: ec.Modifiers.DeprecatedDoc, IsEnumEntry: true,
				Type: Type{Kind: TypeClassifier, Classifier: &self}, Source: spanPtr(ec.Span),
			})
		case member.Field != nil:
			f := member.Field
			m := &f.Modifiers
			as, err := rs.annotations(mScope, m.Annotations)
			if err != nil {
				return nil, err
			}
			typeUse, err := rs.typeUseOnly(as)
			if err != nil {
				return nil, err
			}
			t, err := rs.javaType(mScope, &f.Type, typeUse)
			if err != nil {
				return nil, err
			}
			fStatic := isInterface || m.Has(syntax.ModStatic)
			init, err := rs.fieldInitializerValue(mScope, f, isInterface, &t)
			if err != nil {
				return nil, err
			}
			vis := VisPackage
			switch {
			case isInterface || m.Has(syntax.ModPublic):
				vis = VisPublic
			case m.Has(syntax.ModProtected):
				vis = VisProtectedAndPackage
				if fStatic {
					vis = VisProtectedStatic
				}
			case m.Has(syntax.ModPrivate):
				vis = VisPrivate
			}
			c.Fields = append(c.Fields, Field{
				Name:        f.Name.Name,
				Modifiers:   Modifiers{Visibility: vis, IsAbstract: m.Has(syntax.ModAbstract), IsStatic: fStatic, IsFinal: isInterface || m.Has(syntax.ModFinal)},
				Annotations: as, IsDeprecatedInJavadoc: m.DeprecatedDoc, Type: t,
				InitializerValue: init, HasConstantNotNullInitializer: init != nil, HasInitializer: f.Initializer != nil,
				Source: spanPtr(f.Span),
			})
		case member.Method != nil:
			m := member.Method
			owner := TypeParameterOwner{Kind: OwnerMethod, Class: r.id, Index: uint32(len(c.Methods))}
			if m.ReturnType == nil {
				owner = TypeParameterOwner{Kind: OwnerConstructor, Class: r.id, Index: uint32(len(c.Constructors))}
			}
			tps, err := rs.typeParameters(mScope, m.TypeParameters, owner)
			if err != nil {
				return nil, err
			}
			methodScope := mScope.withOwnTypeParameters(m.TypeParameters, owner)
			as, err := rs.annotations(methodScope, m.Modifiers.Annotations)
			if err != nil {
				return nil, err
			}
			var params []ValueParameter
			for i := range m.Parameters {
				p, err := rs.valueParameter(methodScope, &m.Parameters[i])
				if err != nil {
					return nil, err
				}
				params = append(params, p)
			}
			if m.ReturnType != nil {
				typeUse, err := rs.typeUseOnly(as)
				if err != nil {
					return nil, err
				}
				ret, err := rs.javaType(methodScope, m.ReturnType, typeUse)
				if err != nil {
					return nil, err
				}
				var def *AnnotationArgument
				if m.DefaultValue != nil && isAnnotationType {
					a, err := rs.annotationArgument(methodScope, 0, m.DefaultValue)
					if err != nil {
						return nil, err
					}
					def = &a
				}
				c.Methods = append(c.Methods, Method{
					Name: m.Name.Name,
					Modifiers: Modifiers{Visibility: memberVisibility(&m.Modifiers, isInterface), IsAbstract: methodIsAbstract(m, isInterface),
						IsStatic: m.Modifiers.Has(syntax.ModStatic), IsFinal: m.Modifiers.Has(syntax.ModFinal)},
					IsNative: m.Modifiers.Has(syntax.ModNative), Annotations: as, IsDeprecatedInJavadoc: m.Modifiers.DeprecatedDoc,
					TypeParameters: tps, ValueParameters: params, ReturnType: ret, AnnotationParameterDefaultValue: def,
					Source: spanPtr(m.Span),
				})
			} else {
				vis := memberVisibility(&m.Modifiers, isInterface)
				if isEnum {
					vis = VisPrivate
				}
				c.Constructors = append(c.Constructors, Constructor{
					Modifiers: Modifiers{Visibility: vis, IsFinal: true}, Annotations: as,
					IsDeprecatedInJavadoc: m.Modifiers.DeprecatedDoc, TypeParameters: tps, ValueParameters: params,
					Source: spanPtr(m.Span), IsCompact: m.IsCompactConstructor,
				})
			}
		}
	}
	for i := range decl.RecordComponents {
		p := &decl.RecordComponents[i]
		as, err := rs.annotations(mScope, p.Modifiers.Annotations)
		if err != nil {
			return nil, err
		}
		typeUse, err := rs.typeUseOnly(as)
		if err != nil {
			return nil, err
		}
		t, err := rs.javaType(mScope, &p.Type, typeUse)
		if err != nil {
			return nil, err
		}
		c.RecordComponents = append(c.RecordComponents, RecordComponent{
			Name: p.Name.Name,
			Modifiers: Modifiers{Visibility: memberVisibility(&p.Modifiers, isInterface), IsAbstract: p.Modifiers.Has(syntax.ModAbstract),
				IsStatic: p.Modifiers.Has(syntax.ModStatic), IsFinal: p.Modifiers.Has(syntax.ModFinal)},
			Annotations: as, Type: t, IsVararg: p.IsVarargs, Source: spanPtr(p.Span),
		})
	}
	c.HasDefaultConstructor = !isInterface && len(c.Constructors) == 0
	return c, nil
}

// implicitPermittedTypes is deriveImplicitPermittedTypes: classes of the same compilation unit
// whose direct supertypes include this class.
func (rs *resolver) implicitPermittedTypes(r *sourceClassRef) ([]ClassifierType, error) {
	var candidates []*sourceClassRef
	var collect func(c *sourceClassRef)
	collect = func(c *sourceClassRef) {
		candidates = append(candidates, c)
		for _, m := range c.decl.Members {
			if m.Type != nil {
				collect(&sourceClassRef{file: c.file, decl: m.Type, outer: c, id: c.id.Nested(m.Type.Name.Name)})
			}
		}
	}
	for _, t := range r.file.Unit.Types {
		collect(&sourceClassRef{file: r.file, decl: t, id: sema.TopLevelClassId(r.file.Package, t.Name.Name)})
	}
	var out []ClassifierType
	for _, c := range candidates {
		if c.id == r.id {
			continue
		}
		sts, known, err := rs.supertypes(c.id)
		if err != nil {
			return nil, err
		}
		if !known {
			continue
		}
		for i := range sts {
			if sts[i].Classifier.Kind == ClassifierClass && sts[i].Classifier.Class == r.id {
				out = append(out, ClassifierType{Classifier: Classifier{Kind: ClassifierClass, Class: c.id}})
				break
			}
		}
	}
	return out, nil
}
