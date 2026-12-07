// Package scan decodes everything of a classpath root: every class file (structure, all
// signatures and descriptors, Kotlin metadata with names and types resolved), every
// .kotlin_module and .kotlin_builtins (port of crates/kestrel_jvm/src/scan.rs). It is the
// conformance and throughput check of the JVM layer.
package scan

import (
	"fmt"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/classpath"
	"github.com/agatan/kestrel/internal/jvm/metadata"
	"github.com/agatan/kestrel/internal/jvm/metadata/proto"
	"github.com/agatan/kestrel/internal/jvm/zip"
)

type Stats struct {
	Files, ClassFiles, ClassBytes, KotlinClasses, IncompatibleMetadata uint64
	Signatures, ResolvedNames, KotlinModules, KotlinBuiltins           uint64
}

func (s *Stats) Add(o Stats) {
	s.Files += o.Files
	s.ClassFiles += o.ClassFiles
	s.ClassBytes += o.ClassBytes
	s.KotlinClasses += o.KotlinClasses
	s.IncompatibleMetadata += o.IncompatibleMetadata
	s.Signatures += o.Signatures
	s.ResolvedNames += o.ResolvedNames
	s.KotlinModules += o.KotlinModules
	s.KotlinBuiltins += o.KotlinBuiltins
}

// Root decodes every relevant file of root on all cores; the first failure is returned with
// its file.
func Root(root *classpath.Root, c metadata.Compiler) (Stats, error) {
	var paths []string
	root.Files(func(p string) bool {
		paths = append(paths, p)
		return true
	})
	var (
		next    atomic.Int64
		wg      sync.WaitGroup
		mu      sync.Mutex
		total   Stats
		firstEr error
	)
	for range runtime.GOMAXPROCS(0) {
		wg.Go(func() {
			var local Stats
			var sc Scanner
			for {
				i := int(next.Add(1) - 1)
				if i >= len(paths) {
					break
				}
				s, err := sc.File(root, paths[i], c)
				if err != nil {
					mu.Lock()
					if firstEr == nil {
						firstEr = fmt.Errorf("%s: %w", paths[i], err)
					}
					mu.Unlock()
					break
				}
				local.Add(s)
			}
			mu.Lock()
			total.Add(local)
			mu.Unlock()
		})
	}
	wg.Wait()
	return total, firstEr
}

// Scanner decodes files one after another, reusing its inflate buffer and the slabs of its
// signature parser. A Scanner must not be used concurrently.
type Scanner struct {
	buf zip.Buffer
	sig classfile.SignatureParser
}

// File decodes one file of root.
func (sc *Scanner) File(root *classpath.Root, path string, c metadata.Compiler) (Stats, error) {
	s := Stats{Files: 1}
	if !relevant(path) {
		return s, nil
	}
	data, ok, err := root.Read(path, &sc.buf)
	if err != nil {
		return s, err
	}
	if !ok {
		return s, fmt.Errorf("listed file is not readable")
	}
	switch {
	case strings.HasSuffix(path, ".class"):
		s.ClassFiles, s.ClassBytes = 1, uint64(len(data))
		// The class shares data (zero-copy), which buf reuses: decode fully before the next file.
		err = sc.Class(data, &s, c)
	case strings.HasSuffix(path, ".kotlin_module"):
		var m *metadata.ModuleMapping
		m, err = metadata.LoadModuleMapping(data, metadata.ModuleMappingOptions{SkipMetadataVersionCheck: true, IsJvmPackageNameSupported: true, Compiler: c})
		if err == nil {
			s.KotlinModules = 1
			s.ResolvedNames += uint64(len(m.Annotations))
			for i := range m.Module.OptionalAnnotationClass {
				cl := &m.Module.OptionalAnnotationClass[i]
				w := NewWalk(m.NameResolver, metadata.NewTypeTable(cl.TypeTable), nil)
				w.sig = &sc.sig
				err = w.Class(cl)
				s.ResolvedNames += w.Resolved
				if err != nil {
					break
				}
			}
		}
	default:
		var b *metadata.BuiltInsPackageFragment
		b, err = metadata.ParseBuiltIns(data)
		if err == nil {
			s.KotlinBuiltins = 1
			nr := b.NameResolver()
			if p := b.Fragment.Package; p != nil {
				w := NewWalk(nr, metadata.NewTypeTable(p.TypeTable), nil)
				w.sig = &sc.sig
				err = w.Package(p)
				s.ResolvedNames += w.Resolved
			}
			for i := 0; err == nil && i < len(b.Fragment.Class); i++ {
				cl := &b.Fragment.Class[i]
				w := NewWalk(nr, metadata.NewTypeTable(cl.TypeTable), nil)
				w.sig = &sc.sig
				err = w.Class(cl)
				s.ResolvedNames += w.Resolved
			}
		}
	}
	return s, err
}

func recordComponents(c *classfile.ClassFile) []classfile.RecordComponent {
	if c.RecordComponents == nil {
		return nil
	}
	return *c.RecordComponents
}

func relevant(path string) bool {
	return strings.HasSuffix(path, ".class") || strings.HasSuffix(path, ".kotlin_module") || strings.HasSuffix(path, ".kotlin_builtins")
}

// Class fully decodes one class file, accumulating into s (a one-off Scanner.Class).
func Class(data []byte, s *Stats, c metadata.Compiler) error {
	var sc Scanner
	return sc.Class(data, s, c)
}

// Class fully decodes one class file, accumulating into s.
func (sc *Scanner) Class(data []byte, s *Stats, c metadata.Compiler) error {
	sp := &sc.sig
	class, err := classfile.Parse(data)
	if err != nil {
		return err
	}
	if class.Signature.Set {
		if _, err := sp.ClassSignature(class.Signature.V); err != nil {
			return err
		}
		s.Signatures++
	}
	for i := range class.Fields {
		f := &class.Fields[i]
		if _, err := sp.FieldSignature(f.Descriptor); err != nil {
			return err
		}
		if f.Signature.Set {
			if _, err := sp.FieldSignature(f.Signature.V); err != nil {
				return err
			}
			s.Signatures++
		}
	}
	for i := range class.Methods {
		m := &class.Methods[i]
		if _, err := sp.MethodSignature(m.Descriptor); err != nil {
			return err
		}
		if m.Signature.Set {
			if _, err := sp.MethodSignature(m.Signature.V); err != nil {
				return err
			}
			s.Signatures++
		}
	}
	for i := range recordComponents(class) {
		r := &(*class.RecordComponents)[i]
		if _, err := sp.FieldSignature(r.Descriptor); err != nil {
			return err
		}
		if r.Signature.Set {
			if _, err := sp.FieldSignature(r.Signature.V); err != nil {
				return err
			}
			s.Signatures++
		}
	}
	h, ok := c.ReadHeader(class)
	if !ok {
		return nil
	}
	s.KotlinClasses++
	if !h.IsCompatible() {
		s.IncompatibleMetadata++
	}
	m, err := h.Decode()
	if err != nil {
		return err
	}
	return walkMetadata(m, nil, sp, func(w *Walk) { s.ResolvedNames += w.Resolved })
}

// WalkMetadata walks the decoded metadata of a class; done receives the walk (also on error).
func WalkMetadata(m *metadata.KotlinMetadata, record func(string), done func(*Walk)) error {
	return walkMetadata(m, record, nil, done)
}

func walkMetadata(m *metadata.KotlinMetadata, record func(string), sig *classfile.SignatureParser, done func(*Walk)) error {
	var table *proto.TypeTable
	switch {
	case m.Class != nil:
		table = m.Class.TypeTable
	case m.Package != nil:
		table = m.Package.TypeTable
	case m.Lambda != nil:
		table = m.Lambda.TypeTable
	default:
		return nil
	}
	w := NewWalk(m.NameResolver, metadata.NewTypeTable(table), record)
	w.sig = sig
	var err error
	switch {
	case m.Class != nil:
		err = w.Class(m.Class)
	case m.Package != nil:
		err = w.Package(m.Package)
	default:
		err = w.Function(m.Lambda)
	}
	if done != nil {
		done(w)
	}
	return err
}

const maxTypeDepth = 64

// maxTypeVisits bounds the types one walk expands. Type-table entries are shared (a type id
// can be referenced many times), so a crafted table could make a depth-limited walk
// exponential; real classes stay far below (kotlin-compiler-embeddable's largest: ~10^4).
const maxTypeVisits = 1 << 22

// Walk resolves every name and type reachable from a declaration, the way a deserializer would.
type Walk struct {
	nr       metadata.NameResolver
	table    *metadata.TypeTable
	Resolved uint64
	record   func(string)
	// sig parses the JVM descriptors of the metadata when set (else one-off parses).
	sig *classfile.SignatureParser
	// visits counts the types expanded (maxTypeVisits).
	visits int
}

func (w *Walk) methodDescriptor(desc string) error {
	var err error
	if w.sig != nil {
		_, err = w.sig.MethodSignature(desc)
	} else {
		_, err = classfile.ParseMethodSignature(desc)
	}
	return err
}

func (w *Walk) fieldDescriptor(desc string) error {
	var err error
	if w.sig != nil {
		_, err = w.sig.FieldSignature(desc)
	} else {
		_, err = classfile.ParseFieldSignature(desc)
	}
	return err
}

func NewWalk(nr metadata.NameResolver, table *metadata.TypeTable, record func(string)) *Walk {
	return &Walk{nr: nr, table: table, record: record}
}

func (w *Walk) name(id int32) error {
	s, err := w.nr.String(id)
	if err != nil {
		return err
	}
	w.Resolved++
	if w.record != nil {
		w.record(s)
	}
	return nil
}

func (w *Walk) classID(id int32) error {
	s, err := w.nr.QualifiedClassName(id)
	if err != nil {
		return err
	}
	local, err := w.nr.IsLocalClassName(id)
	if err != nil {
		return err
	}
	w.Resolved++
	if w.record != nil {
		if local {
			s += " (local)"
		}
		w.record(s)
	}
	return nil
}

func (w *Walk) annotations(list []proto.Annotation) error {
	for i := range list {
		a := &list[i]
		if err := w.classID(a.Id); err != nil {
			return err
		}
		for j := range a.Argument {
			if err := w.name(a.Argument[j].NameId); err != nil {
				return err
			}
			if err := w.value(&a.Argument[j].Value, 0); err != nil {
				return err
			}
		}
	}
	return nil
}

func (w *Walk) value(v *proto.AnnotationValue, depth int) error {
	if depth > maxTypeDepth {
		return &metadata.MetadataError{Reason: "annotation value nesting too deep"}
	}
	if v.StringValue.Set {
		if err := w.name(v.StringValue.V); err != nil {
			return err
		}
	}
	if v.ClassId.Set {
		if err := w.classID(v.ClassId.V); err != nil {
			return err
		}
	}
	if v.EnumValueId.Set {
		if err := w.name(v.EnumValueId.V); err != nil {
			return err
		}
	}
	if v.Annotation != nil {
		if err := w.annotations([]proto.Annotation{*v.Annotation}); err != nil {
			return err
		}
	}
	for i := range v.ArrayElement {
		if err := w.value(&v.ArrayElement[i], depth+1); err != nil {
			return err
		}
	}
	return nil
}

func (w *Walk) ty(t *proto.Type, depth int) error {
	if depth > maxTypeDepth {
		return &metadata.MetadataError{Reason: "type nesting too deep"}
	}
	if w.visits++; w.visits > maxTypeVisits {
		return &metadata.MetadataError{Reason: "type table expands to too many types"}
	}
	for _, id := range [2]proto.Opt[int32]{t.ClassName, t.TypeAliasName} {
		if id.Set {
			if err := w.classID(id.V); err != nil {
				return err
			}
		}
	}
	for _, id := range [2]proto.Opt[int32]{t.TypeParameterName, t.FlexibleTypeCapabilitiesId} {
		if id.Set {
			if err := w.name(id.V); err != nil {
				return err
			}
		}
	}
	if err := w.annotations(t.Annotation); err != nil {
		return err
	}
	if err := w.annotations(t.BuiltinsTypeAnnotation); err != nil {
		return err
	}
	table := w.table
	for i := range t.Argument {
		at, err := table.ArgumentType(&t.Argument[i])
		if err != nil {
			return err
		}
		if at != nil {
			if err := w.ty(at, depth+1); err != nil {
				return err
			}
		}
	}
	for _, get := range [3]func(*proto.Type) (*proto.Type, error){table.FlexibleUpperBound, table.OuterType, table.AbbreviatedType} {
		n, err := get(t)
		if err != nil {
			return err
		}
		if n != nil {
			if err := w.ty(n, depth+1); err != nil {
				return err
			}
		}
	}
	return nil
}

func (w *Walk) types(ts []*proto.Type, err error) error {
	if err != nil {
		return err
	}
	for _, t := range ts {
		if err := w.ty(t, 0); err != nil {
			return err
		}
	}
	return nil
}

func (w *Walk) one(t *proto.Type, err error) error {
	if err != nil {
		return err
	}
	return w.ty(t, 0)
}

func (w *Walk) opt(t *proto.Type, err error) error {
	if err != nil || t == nil {
		return err
	}
	return w.ty(t, 0)
}

func (w *Walk) typeParameters(tps []proto.TypeParameter) error {
	for i := range tps {
		tp := &tps[i]
		if err := w.name(tp.Name); err != nil {
			return err
		}
		if err := w.annotations(tp.Annotation); err != nil {
			return err
		}
		if err := w.types(w.table.UpperBounds(nil, tp)); err != nil {
			return err
		}
	}
	return nil
}

func (w *Walk) valueParameters(vps []proto.ValueParameter) error {
	for i := range vps {
		vp := &vps[i]
		if err := w.name(vp.Name); err != nil {
			return err
		}
		if err := w.annotations(vp.Annotation); err != nil {
			return err
		}
		if err := w.one(w.table.ValueParameterType(vp)); err != nil {
			return err
		}
		if err := w.opt(w.table.VarargElementType(vp)); err != nil {
			return err
		}
	}
	return nil
}

// Function walks a function; its own type table (a lambda's) takes precedence.
func (w *Walk) Function(f *proto.Function) error {
	if f.TypeTable != nil {
		prev := w.table
		w.table = metadata.NewTypeTable(f.TypeTable)
		defer func() { w.table = prev }()
	}
	if err := w.name(f.Name); err != nil {
		return err
	}
	if err := w.typeParameters(f.TypeParameter); err != nil {
		return err
	}
	if err := w.one(w.table.FunctionReturnType(f)); err != nil {
		return err
	}
	if err := w.opt(w.table.FunctionReceiverType(f)); err != nil {
		return err
	}
	if err := w.types(w.table.FunctionContextReceiverTypes(nil, f)); err != nil {
		return err
	}
	if err := w.valueParameters(f.ValueParameter); err != nil {
		return err
	}
	if err := w.valueParameters(f.ContextParameter); err != nil {
		return err
	}
	if err := w.annotations(f.Annotation); err != nil {
		return err
	}
	if f.JvmMethodSignature != nil {
		return w.jvmMethod(f.JvmMethodSignature)
	}
	return nil
}

func (w *Walk) jvmMethod(sig *proto.JvmMethodSignature) error {
	if sig.Name.Set {
		if err := w.name(sig.Name.V); err != nil {
			return err
		}
	}
	if sig.Desc.Set {
		desc, err := w.nr.String(sig.Desc.V)
		if err != nil {
			return err
		}
		if err := w.methodDescriptor(desc); err != nil {
			return err
		}
		w.Resolved++
		if w.record != nil {
			w.record(desc)
		}
	}
	return nil
}

func (w *Walk) property(p *proto.Property) error {
	if err := w.name(p.Name); err != nil {
		return err
	}
	if err := w.typeParameters(p.TypeParameter); err != nil {
		return err
	}
	if err := w.one(w.table.PropertyReturnType(p)); err != nil {
		return err
	}
	if err := w.opt(w.table.PropertyReceiverType(p)); err != nil {
		return err
	}
	if err := w.types(w.table.PropertyContextReceiverTypes(nil, p)); err != nil {
		return err
	}
	if p.SetterValueParameter != nil {
		if err := w.valueParameters([]proto.ValueParameter{*p.SetterValueParameter}); err != nil {
			return err
		}
	}
	if err := w.annotations(p.Annotation); err != nil {
		return err
	}
	sig := p.JvmPropertySignature
	if sig == nil {
		return nil
	}
	if f := sig.Field; f != nil {
		if f.Name.Set {
			if err := w.name(f.Name.V); err != nil {
				return err
			}
		}
		if f.Desc.Set {
			desc, err := w.nr.String(f.Desc.V)
			if err != nil {
				return err
			}
			if err := w.fieldDescriptor(desc); err != nil {
				return err
			}
			w.Resolved++
			if w.record != nil {
				w.record(desc)
			}
		}
	}
	for _, m := range [4]*proto.JvmMethodSignature{sig.SyntheticMethod, sig.Getter, sig.Setter, sig.DelegateMethod} {
		if m != nil {
			if err := w.jvmMethod(m); err != nil {
				return err
			}
		}
	}
	return nil
}

func (w *Walk) typeAlias(a *proto.TypeAlias) error {
	if err := w.name(a.Name); err != nil {
		return err
	}
	if err := w.typeParameters(a.TypeParameter); err != nil {
		return err
	}
	u, err := w.table.TypeAliasUnderlyingType(a)
	if err != nil {
		return err
	}
	e, err := w.table.TypeAliasExpandedType(a)
	if err != nil {
		return err
	}
	if err := w.ty(u, 0); err != nil {
		return err
	}
	if err := w.ty(e, 0); err != nil {
		return err
	}
	return w.annotations(a.Annotation)
}

// Package walks a package (file facade or multifile part).
func (w *Walk) Package(p *proto.Package) error {
	for i := range p.Function {
		if err := w.Function(&p.Function[i]); err != nil {
			return err
		}
	}
	for i := range p.Property {
		if err := w.property(&p.Property[i]); err != nil {
			return err
		}
	}
	for i := range p.TypeAlias {
		if err := w.typeAlias(&p.TypeAlias[i]); err != nil {
			return err
		}
	}
	for i := range p.JvmPackageLocalVariable {
		if err := w.property(&p.JvmPackageLocalVariable[i]); err != nil {
			return err
		}
	}
	if p.JvmPackageModuleName.Set {
		return w.name(p.JvmPackageModuleName.V)
	}
	return nil
}

// Class walks a class.
func (w *Walk) Class(c *proto.Class) error {
	if err := w.classID(c.FqName); err != nil {
		return err
	}
	if c.CompanionObjectName.Set {
		if err := w.name(c.CompanionObjectName.V); err != nil {
			return err
		}
	}
	if err := w.typeParameters(c.TypeParameter); err != nil {
		return err
	}
	if err := w.types(w.table.ClassSupertypes(nil, c)); err != nil {
		return err
	}
	if err := w.types(w.table.ClassContextReceiverTypes(nil, c)); err != nil {
		return err
	}
	if err := w.opt(w.table.InlineClassUnderlyingType(c)); err != nil {
		return err
	}
	for _, n := range c.NestedClassName {
		if err := w.name(n); err != nil {
			return err
		}
	}
	for _, n := range c.SealedSubclassFqName {
		if err := w.classID(n); err != nil {
			return err
		}
	}
	for i := range c.Constructor {
		k := &c.Constructor[i]
		if err := w.valueParameters(k.ValueParameter); err != nil {
			return err
		}
		if k.JvmConstructorSignature != nil {
			if err := w.jvmMethod(k.JvmConstructorSignature); err != nil {
				return err
			}
		}
	}
	for i := range c.Function {
		if err := w.Function(&c.Function[i]); err != nil {
			return err
		}
	}
	for i := range c.Property {
		if err := w.property(&c.Property[i]); err != nil {
			return err
		}
	}
	for i := range c.TypeAlias {
		if err := w.typeAlias(&c.TypeAlias[i]); err != nil {
			return err
		}
	}
	for i := range c.EnumEntry {
		if e := &c.EnumEntry[i]; e.Name.Set {
			if err := w.name(e.Name.V); err != nil {
				return err
			}
		}
	}
	for i := range c.JvmClassLocalVariable {
		if err := w.property(&c.JvmClassLocalVariable[i]); err != nil {
			return err
		}
	}
	if c.JvmClassModuleName.Set {
		if err := w.name(c.JvmClassModuleName.V); err != nil {
			return err
		}
	}
	return w.annotations(c.Annotation)
}
