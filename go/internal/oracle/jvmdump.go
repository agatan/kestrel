package oracle

import (
	"bytes"
	"fmt"
	"strconv"
	"strings"

	"github.com/agatan/ktrs/go/internal/jvm/classfile"
	"github.com/agatan/ktrs/go/internal/jvm/classpath"
	"github.com/agatan/ktrs/go/internal/jvm/metadata"
	"github.com/agatan/ktrs/go/internal/jvm/scan"
	"github.com/agatan/ktrs/go/internal/rsdebug"
)

// jvmOut is the Go side of crates/ktrs_oracle/src/jvm_dump.rs.
type jvmOut struct{ p rsdebug.Printer }

func (o *jvmOut) line(key string, v any) {
	o.p.Str(key)
	o.p.B = append(o.p.B, ' ')
	o.p.Value(v)
	o.p.B = append(o.p.B, '\n')
}

func (o *jvmOut) err(key string, e error) {
	o.p.Str(key + " error: " + e.Error() + "\n")
}

// raw writes a value already in Debug form.
func (o *jvmOut) raw(key, debug string) { o.p.Str(key + " " + debug + "\n") }

type sizePair struct {
	name string
	n    int
}

func (s sizePair) RustDebug(p *rsdebug.Printer) { p.Tuple(s.name, s.n) }

type partFacade struct {
	part   string
	facade rsdebug.Opt[string]
}

func (x partFacade) RustDebug(p *rsdebug.Printer) { p.Tuple(x.part, x.facade) }

type packageLine struct {
	fq    string
	parts []partFacade
	meta  []string
}

func (x packageLine) RustDebug(p *rsdebug.Printer) { p.Tuple(x.fq, x.parts, x.meta) }

func strip(attrs []classfile.RawAttribute, sizes []sizePair, owner string) []sizePair {
	for i := range attrs {
		sizes = append(sizes, sizePair{owner + ":" + attrs[i].Name, len(attrs[i].Data)})
		attrs[i].Data = nil
	}
	return sizes
}

// dumpJVMFile is jvm_dump::dump_file.
func dumpJVMFile(root *classpath.Root, path string, o *jvmOut, buf []byte) []byte {
	o.p.Str("== " + path + "\n")
	if !(strings.HasSuffix(path, ".class") || strings.HasSuffix(path, ".kotlin_module") || strings.HasSuffix(path, ".kotlin_builtins")) {
		return buf
	}
	data, ok, err := root.Read(path, buf)
	if err != nil {
		o.err("read", err)
		return buf
	}
	if !ok {
		o.line("read", "missing")
		return buf
	}
	if root.Kind == classpath.JarRoot && cap(data) > cap(buf) {
		buf = data[:0]
	}
	c := metadata.RustOracle
	switch {
	case strings.HasSuffix(path, ".class"):
		dumpClass(data, o, c)
	case strings.HasSuffix(path, ".kotlin_module"):
		m, err := metadata.LoadModuleMapping(data, metadata.ModuleMappingOptions{SkipMetadataVersionCheck: true, IsJvmPackageNameSupported: true, Compiler: c})
		if err != nil {
			o.err("module", err)
			return buf
		}
		o.line("version", m.Version)
		o.line("module", *m.Module)
		for _, p := range m.Packages {
			pl := packageLine{fq: p.PackageFqName, meta: p.MetadataParts}
			for _, part := range p.Parts() {
				f, ok := p.MultifileFacadeName(part)
				pl.parts = append(pl.parts, partFacade{part, rsdebug.Opt[string]{V: f, Set: ok}})
			}
			if pl.meta == nil {
				pl.meta = []string{}
			}
			o.line("package", pl)
		}
		o.line("annotations", nonNil(m.Annotations))
		for i := range m.Module.OptionalAnnotationClass {
			cl := &m.Module.OptionalAnnotationClass[i]
			names := []string{}
			w := scan.NewWalk(m.NameResolver, metadata.NewTypeTable(cl.TypeTable), func(s string) { names = append(names, s) })
			finishWalk(o, &names, w.Class(cl))
		}
	default:
		b, err := metadata.ParseBuiltIns(data)
		if err != nil {
			o.err("builtins", err)
			return buf
		}
		var p rsdebug.Printer
		p.Variant("BuiltInsBinaryVersion", b.Version)
		o.raw("version", string(p.B))
		o.line("fragment", *b.Fragment)
		nr := b.NameResolver()
		if pk := b.Fragment.Package; pk != nil {
			names := []string{}
			w := scan.NewWalk(nr, metadata.NewTypeTable(pk.TypeTable), func(s string) { names = append(names, s) })
			finishWalk(o, &names, w.Package(pk))
		}
		for i := range b.Fragment.Class {
			cl := &b.Fragment.Class[i]
			names := []string{}
			w := scan.NewWalk(nr, metadata.NewTypeTable(cl.TypeTable), func(s string) { names = append(names, s) })
			finishWalk(o, &names, w.Class(cl))
		}
	}
	return buf
}

// orEmpty prints nil annotations as Rust's empty Annotations value.
func orEmpty(a *classfile.Annotations) classfile.Annotations {
	if a == nil {
		return classfile.Annotations{}
	}
	return *a
}

func nonNil(s []string) []string {
	if s == nil {
		return []string{}
	}
	return s
}

func finishWalk(o *jvmOut, names *[]string, err error) {
	o.line("names", *names)
	if err != nil {
		o.err("walk", err)
	}
}

func dumpResult[T any](o *jvmOut, key string, v T, err error) {
	if err != nil {
		o.err(key, err)
		return
	}
	o.line(key, v)
}

func dumpClass(data []byte, o *jvmOut, comp metadata.Compiler) {
	c, err := classfile.Parse(data)
	if err != nil {
		o.err("class", err)
		return
	}
	var sizes []sizePair
	sizes = strip(c.OtherAttributes, sizes, "class")
	for i := range c.Fields {
		sizes = strip(c.Fields[i].OtherAttributes, sizes, "field"+strconv.Itoa(i))
	}
	for i := range c.Methods {
		sizes = strip(c.Methods[i].OtherAttributes, sizes, "method"+strconv.Itoa(i))
	}
	var records []classfile.RecordComponent
	if c.RecordComponents != nil {
		records = *c.RecordComponents
	}
	for i := range records {
		sizes = strip(records[i].OtherAttributes, sizes, "record"+strconv.Itoa(i))
	}
	o.line("minor_version", c.MinorVersion)
	o.line("major_version", c.MajorVersion)
	o.line("access_flags", c.AccessFlags)
	o.line("this_class", c.ThisClass)
	o.line("super_class", c.SuperClass)
	o.line("interfaces", c.Interfaces)
	o.line("fields", c.Fields)
	o.line("methods", c.Methods)
	o.line("signature", c.Signature)
	o.line("source_file", c.SourceFile)
	o.line("inner_classes", c.InnerClasses)
	o.line("enclosing_method", c.EnclosingMethod)
	o.line("nest_host", c.NestHost)
	o.line("nest_members", c.NestMembers)
	o.line("permitted_subclasses", c.PermittedSubclasses)
	o.line("record_components", c.RecordComponents)
	o.line("module", c.Module)
	o.line("module_packages", c.ModulePackages)
	o.line("module_main_class", c.ModuleMainClass)
	o.line("deprecated", c.Deprecated)
	o.line("synthetic_attribute", c.SyntheticAttribute)
	o.line("annotations", orEmpty(c.Annotations))
	o.line("other_attributes", c.OtherAttributes)
	o.line("attribute_sizes", sizes)
	if c.Signature.Set {
		v, err := classfile.ParseClassSignature(c.Signature.V)
		dumpResult(o, "class_signature", v, err)
	}
	for i := range c.Fields {
		f := &c.Fields[i]
		v, err := classfile.ParseFieldSignature(f.Descriptor)
		dumpResult(o, "field_descriptor", v, err)
		if f.Signature.Set {
			v, err := classfile.ParseFieldSignature(f.Signature.V)
			dumpResult(o, "field_signature", v, err)
		}
	}
	for i := range c.Methods {
		m := &c.Methods[i]
		v, err := classfile.ParseMethodSignature(m.Descriptor)
		dumpResult(o, "method_descriptor", v, err)
		if m.Signature.Set {
			v, err := classfile.ParseMethodSignature(m.Signature.V)
			dumpResult(o, "method_signature", v, err)
		}
	}
	for i := range records {
		r := &records[i]
		v, err := classfile.ParseFieldSignature(r.Descriptor)
		dumpResult(o, "record_descriptor", v, err)
		if r.Signature.Set {
			v, err := classfile.ParseFieldSignature(r.Signature.V)
			dumpResult(o, "record_signature", v, err)
		}
	}
	h, ok := comp.ReadHeader(c)
	if !ok {
		o.raw("header", "None")
		return
	}
	o.line("header", *h)
	o.line("header_compatible", h.IsCompatible())
	m, err := h.Decode()
	if err != nil {
		o.err("metadata", err)
		return
	}
	names := []string{}
	rec := func(s string) { names = append(names, s) }
	switch {
	case m.Class != nil:
		o.line("metadata_class", *m.Class)
	case m.Package != nil:
		o.line("metadata_package", *m.Package)
		if h.Kind == metadata.KindMultifileClassPart {
			o.line("facade_class_name", m.FacadeClassName)
		}
	case m.Lambda != nil:
		o.line("metadata_lambda", *m.Lambda)
	case h.Kind == metadata.KindSyntheticClass:
		o.raw("metadata_synthetic", "()")
		return
	case h.Kind == metadata.KindMultifileClass:
		o.line("metadata_parts", nonNil(m.PartClassNames))
		return
	default:
		o.raw("metadata_unknown", "()")
		return
	}
	err = scan.WalkMetadata(m, rec, nil)
	finishWalk(o, &names, err)
}

// JVMDump is the dump of one file of a root (`ktrs-oracle jvm-file`).
func JVMDump(root *classpath.Root, path string) string {
	var o jvmOut
	dumpJVMFile(root, path, &o, nil)
	return string(o.p.B)
}

// CompareJVM compares the Go and Rust dumps of every file of a classpath root.
func CompareJVM(oracle, rootPath string) (files int, mismatches []Mismatch, err error) {
	out, err := run(oracle, "digest-jvm", rootPath)
	if err != nil {
		return 0, nil, err
	}
	type digest struct {
		n int
		h uint64
	}
	rust := map[string]digest{}
	var order []string
	for _, l := range strings.Split(strings.TrimSuffix(string(out), "\n"), "\n") {
		f := strings.Split(l, "\t")
		if len(f) != 3 {
			return 0, nil, fmt.Errorf("ktrs-oracle digest-jvm: bad line %q", l)
		}
		n, err1 := strconv.Atoi(f[1])
		h, err2 := strconv.ParseUint(f[2], 16, 64)
		if err1 != nil || err2 != nil {
			return 0, nil, fmt.Errorf("ktrs-oracle digest-jvm: bad line %q", l)
		}
		rust[f[0]] = digest{n, h}
		order = append(order, f[0])
	}
	root, err := classpath.OpenRoot(rootPath, classpath.DefaultOptions())
	if err != nil {
		return 0, nil, err
	}
	var goPaths []string
	root.Files(func(p string) bool {
		goPaths = append(goPaths, p)
		return true
	})
	if strings.Join(goPaths, "\n") != strings.Join(order, "\n") {
		return 0, nil, fmt.Errorf("%s: file lists differ (Go %d, Rust %d files)", rootPath, len(goPaths), len(order))
	}
	var buf []byte
	var o jvmOut
	for _, p := range goPaths {
		o.p.B = o.p.B[:0]
		buf = dumpJVMFile(root, p, &o, buf)
		d := rust[p]
		if d.n == bytes.Count(o.p.B, []byte{'\n'}) && d.h == FNV64(o.p.B) {
			continue
		}
		full, err := run(oracle, "jvm-file", rootPath, p)
		if err != nil {
			return 0, nil, err
		}
		m, ok := FirstDifference(rootPath+"!/"+p, full, o.p.B)
		if !ok {
			return 0, nil, fmt.Errorf("%s: digests differ but dumps are equal", p)
		}
		mismatches = append(mismatches, m)
	}
	return len(goPaths), mismatches, nil
}
