package firjava

import (
	"testing"

	"github.com/agatan/ktrs/go/internal/sema"
	ts "github.com/agatan/ktrs/go/internal/sema/typesystem"
)

// annotationsSession is a Session that only knows class annotations.
type annotationsSession struct {
	annotations map[sema.ClassId][]sema.AnnotationValue
	settings    *LanguageSettings
}

func (s *annotationsSession) ClassSymbol(sema.ClassId) (sema.ClassSymbol, bool) { return 0, false }
func (s *annotationsSession) ClassAnnotations(id sema.ClassId) ([]sema.AnnotationValue, bool) {
	a, ok := s.annotations[id]
	return a, ok
}
func (s *annotationsSession) TypeEnv() ts.Env             { return nil }
func (s *annotationsSession) Settings() *LanguageSettings { return s.settings }

// JSR-305 nicknames annotating each other resolve to no qualifier instead of recursing.
func TestCyclicTypeQualifierNicknames(t *testing.T) {
	nickname := sema.AnnotationValue{ClassId: sema.ParseClassId("javax/annotation/meta/TypeQualifierNickname")}
	a, b := sema.ParseClassId("p/A"), sema.ParseClassId("p/B")
	s := &annotationsSession{settings: NewLanguageSettings(ts.LatestStable), annotations: map[sema.ClassId][]sema.AnnotationValue{
		a: {nickname, {ClassId: b}},
		b: {nickname, {ClassId: a}},
	}}
	if q := (qualifierResolver{s}).resolveTypeQualifierAnnotation(&sema.AnnotationValue{ClassId: a}); q != nil {
		t.Fatalf("resolved %v", q.ClassId)
	}
}
