package java

import "github.com/agatan/ktrs/go/internal/sema"

// SourceFile is a Java source file of the module; Text is read from Path on first use when
// nil.
type SourceFile struct {
	Path string
	Text *string
}

type sourceIndex struct {
	packages map[sema.FqName]struct{}
}

type sourceClassRef struct{}

type sourceSet struct{ files []SourceFile }

func newSourceSet(files []SourceFile) *sourceSet { return &sourceSet{files} }

func (s *sourceSet) index() (*sourceIndex, error) { return &sourceIndex{}, nil }

func (s *Session) sourceClass(sema.ClassId) (*sourceClassRef, error)          { return nil, nil }
func (s *Session) sourceClassIfIndexed(sema.ClassId) (*sourceClassRef, error) { return nil, nil }
func buildSourceClass(*Session, *sourceClassRef) (*Class, error)              { panic("sources") }
func sourceClassShape(*sourceClassRef) *ClassShape                            { panic("sources") }
func (s *Session) sourceSupertypes(sema.ClassId, *sourceClassRef) ([]ClassifierType, bool, error) {
	panic("sources")
}
func sourceClassAnnotations(*Session, *sourceClassRef) ([]Annotation, error) { panic("sources") }
func (s *Session) guardedConstant(sema.ClassId, sema.Name, *sourceClassRef) (*Constant, error) {
	panic("sources")
}
func sourceDeclaresField(*sourceClassRef, sema.Name) bool { panic("sources") }
