package classfile

import (
	"slices"

	"github.com/agatan/ktrs/go/internal/rsdebug"
)

// Access flags (JVMS tables 4.1-B, 4.5-A, 4.6-A, 4.7.6-A, 4.7.24-A).
const (
	AccPublic       = 0x0001
	AccPrivate      = 0x0002
	AccProtected    = 0x0004
	AccStatic       = 0x0008
	AccFinal        = 0x0010
	AccSuper        = 0x0020 // class: ACC_SUPER; method: ACC_SYNCHRONIZED
	AccSynchronized = 0x0020
	AccVolatile     = 0x0040 // field: ACC_VOLATILE; method: ACC_BRIDGE
	AccBridge       = 0x0040
	AccTransient    = 0x0080 // field: ACC_TRANSIENT; method: ACC_VARARGS
	AccVarargs      = 0x0080
	AccNative       = 0x0100
	AccInterface    = 0x0200
	AccAbstract     = 0x0400
	AccStrict       = 0x0800
	AccSynthetic    = 0x1000
	AccAnnotation   = 0x2000
	AccEnum         = 0x4000
	AccModule       = 0x8000 // class: ACC_MODULE; parameter: ACC_MANDATED
	AccMandated     = 0x8000
)

type RawAttribute struct {
	Name string `rs:"name"`
	Data []byte `rs:"data"`
}

type InnerClass struct {
	InnerClass  string              `rs:"inner_class"`
	OuterClass  rsdebug.Opt[string] `rs:"outer_class"`
	InnerName   rsdebug.Opt[string] `rs:"inner_name"` // unset for anonymous classes
	AccessFlags uint16              `rs:"access_flags"`
}

// NameAndDescriptor is a (name, descriptor) pair.
type NameAndDescriptor struct {
	Name, Descriptor string
}

func (n NameAndDescriptor) RustDebug(p *rsdebug.Printer) { p.Tuple(n.Name, n.Descriptor) }

type EnclosingMethod struct {
	Class  string                         `rs:"class"`
	Method rsdebug.Opt[NameAndDescriptor] `rs:"method"` // unset when not enclosed by a method
}

type MethodParameter struct {
	Name        rsdebug.Opt[string] `rs:"name"`
	AccessFlags uint16              `rs:"access_flags"`
}

type RecordComponent struct {
	Name            string              `rs:"name"`
	Descriptor      string              `rs:"descriptor"`
	Signature       rsdebug.Opt[string] `rs:"signature"`
	Annotations     *Annotations        `rs:"annotations,zero"` // nil without annotations
	OtherAttributes []RawAttribute      `rs:"other_attributes"`
}

// ModuleAttribute is the Module attribute (JVMS 4.7.25).
type ModuleAttribute struct {
	Name     string              `rs:"name"`
	Flags    uint16              `rs:"flags"`
	Version  rsdebug.Opt[string] `rs:"version"`
	Requires []ModuleRequires    `rs:"requires"`
	Exports  []ModuleExports     `rs:"exports"`
	Opens    []ModuleExports     `rs:"opens"`
	Uses     []string            `rs:"uses"` // service interfaces (internal names)
	Provides []ModuleProvides    `rs:"provides"`
}

// Module flags (requires_flags / exports_flags / module_flags).
const (
	ModuleOpen        = 0x0020
	ModuleTransitive  = 0x0020
	ModuleStaticPhase = 0x0040
	ModuleSynthetic   = 0x1000
	ModuleMandated    = 0x8000
)

type ModuleRequires struct {
	Module  string              `rs:"module"`
	Flags   uint16              `rs:"flags"`
	Version rsdebug.Opt[string] `rs:"version"`
}

// ModuleExports is an exports or opens entry; To empty means unqualified.
type ModuleExports struct {
	Package string   `rs:"package"` // internal form (java/lang)
	Flags   uint16   `rs:"flags"`
	To      []string `rs:"to"`
}

// ModuleProvides is a (service, implementations) pair.
type ModuleProvides struct {
	Service         string
	Implementations []string
}

func (m ModuleProvides) RustDebug(p *rsdebug.Printer) { p.Tuple(m.Service, m.Implementations) }

// ExportsPackage: pkg is exported to module (to == "": to everyone, i.e. unqualified only).
func (m *ModuleAttribute) ExportsPackage(pkg, to string) bool {
	for _, e := range m.Exports {
		if e.Package != pkg {
			continue
		}
		if len(e.To) == 0 {
			return true
		}
		if to != "" {
			for _, t := range e.To {
				if t == to {
					return true
				}
			}
		}
	}
	return false
}

type FieldInfo struct {
	AccessFlags        uint16              `rs:"access_flags"`
	Name               string              `rs:"name"`
	Descriptor         string              `rs:"descriptor"`
	Signature          rsdebug.Opt[string] `rs:"signature"`
	ConstantValue      *Constant           `rs:"constant_value"`
	Deprecated         bool                `rs:"deprecated"`
	SyntheticAttribute bool                `rs:"synthetic_attribute"`
	Annotations        *Annotations        `rs:"annotations,zero"` // nil without annotations
	OtherAttributes    []RawAttribute      `rs:"other_attributes"`
}

type MethodInfo struct {
	AccessFlags       uint16              `rs:"access_flags"`
	Name              string              `rs:"name"`
	Descriptor        string              `rs:"descriptor"`
	Signature         rsdebug.Opt[string] `rs:"signature"`
	Exceptions        []string            `rs:"exceptions"`
	Parameters        *[]MethodParameter  `rs:"parameters"` // nil without MethodParameters
	AnnotationDefault *ElementValue       `rs:"annotation_default"`
	// Indexed by the attribute's own parameter numbering, which javac does not always align
	// with the descriptor (synthetic/mandated parameters); consumers must reconcile.
	VisibleParameterAnnotations   *[][]Annotation `rs:"visible_parameter_annotations"`
	InvisibleParameterAnnotations *[][]Annotation `rs:"invisible_parameter_annotations"`
	Deprecated                    bool            `rs:"deprecated"`
	SyntheticAttribute            bool            `rs:"synthetic_attribute"`
	HasCode                       bool            `rs:"has_code"`
	Annotations                   *Annotations    `rs:"annotations,zero"` // nil without annotations
	OtherAttributes               []RawAttribute  `rs:"other_attributes"` // includes Code (undecoded)
}

type ClassFile struct {
	MinorVersion        uint16              `rs:"minor_version"`
	MajorVersion        uint16              `rs:"major_version"`
	ConstantPool        ConstantPool        `rs:"-"`
	AccessFlags         uint16              `rs:"access_flags"`
	ThisClass           string              `rs:"this_class"`
	SuperClass          rsdebug.Opt[string] `rs:"super_class"` // unset only for java/lang/Object and module-info
	Interfaces          []string            `rs:"interfaces"`
	Fields              []FieldInfo         `rs:"fields"`
	Methods             []MethodInfo        `rs:"methods"`
	Signature           rsdebug.Opt[string] `rs:"signature"`
	SourceFile          rsdebug.Opt[string] `rs:"source_file"`
	InnerClasses        []InnerClass        `rs:"inner_classes"`
	EnclosingMethod     *EnclosingMethod    `rs:"enclosing_method"`
	NestHost            rsdebug.Opt[string] `rs:"nest_host"`
	NestMembers         []string            `rs:"nest_members"`
	PermittedSubclasses []string            `rs:"permitted_subclasses"`
	RecordComponents    *[]RecordComponent  `rs:"record_components"` // nil when not a record
	Module              *ModuleAttribute    `rs:"module"`
	ModulePackages      []string            `rs:"module_packages"`
	ModuleMainClass     rsdebug.Opt[string] `rs:"module_main_class"`
	Deprecated          bool                `rs:"deprecated"`
	SyntheticAttribute  bool                `rs:"synthetic_attribute"`
	Annotations         *Annotations        `rs:"annotations,zero"` // nil without annotations
	OtherAttributes     []RawAttribute      `rs:"other_attributes"`
}

func (c *ClassFile) IsInterface() bool  { return c.AccessFlags&AccInterface != 0 }
func (c *ClassFile) IsAnnotation() bool { return c.AccessFlags&AccAnnotation != 0 }
func (c *ClassFile) IsEnum() bool       { return c.AccessFlags&AccEnum != 0 }
func (c *ClassFile) IsModule() bool     { return c.AccessFlags&AccModule != 0 }
func (c *ClassFile) IsSynthetic() bool {
	return c.AccessFlags&AccSynthetic != 0 || c.SyntheticAttribute
}

// SelfInnerClass is the InnerClasses entry of the class itself.
func (c *ClassFile) SelfInnerClass() (*InnerClass, bool) {
	for i := range c.InnerClasses {
		if c.InnerClasses[i].InnerClass == c.ThisClass {
			return &c.InnerClasses[i], true
		}
	}
	return nil, false
}

// Parse parses a class file. The result shares data (see the package comment).
func Parse(data []byte) (*ClassFile, error) {
	r := reader{data: data}
	magic, err := r.u4()
	if err != nil {
		return nil, err
	}
	if magic != 0xCAFEBABE {
		return nil, r.error("bad magic")
	}
	c := &ClassFile{}
	if c.MinorVersion, err = r.u2(); err != nil {
		return nil, err
	}
	if c.MajorVersion, err = r.u2(); err != nil {
		return nil, err
	}
	cp, err := parseConstantPool(&r)
	if err != nil {
		return nil, err
	}
	c.ConstantPool = cp
	cp.st = new(parseState)
	if c.AccessFlags, err = r.u2(); err != nil {
		return nil, err
	}
	idx, err := r.u2()
	if err != nil {
		return nil, err
	}
	if c.ThisClass, err = cp.ClassName(idx); err != nil {
		return nil, err
	}
	if idx, err = r.u2(); err != nil {
		return nil, err
	}
	if c.SuperClass, err = cp.optClassName(idx); err != nil {
		return nil, err
	}
	if c.Interfaces, err = classList(&r, &cp); err != nil {
		return nil, err
	}
	n, err := r.u2()
	if err != nil {
		return nil, err
	}
	if err := r.fits(int(n), 8); err != nil {
		return nil, err
	}
	c.Fields = make([]FieldInfo, n)
	for i := range c.Fields {
		if err := parseField(&r, &cp, &c.Fields[i]); err != nil {
			return nil, err
		}
	}
	if n, err = r.u2(); err != nil {
		return nil, err
	}
	// Nearly every method keeps one raw attribute (Code): reserve the arena for them.
	cp.st.attrs = slices.Grow(cp.st.attrs, int(n)+2)
	if err := r.fits(int(n), 8); err != nil {
		return nil, err
	}
	c.Methods = make([]MethodInfo, n)
	for i := range c.Methods {
		if err := parseMethod(&r, &cp, &c.Methods[i]); err != nil {
			return nil, err
		}
	}
	c.OtherAttributes, err = parseAttributes(&r, &cp, func(name string, a *reader) (bool, error) {
		var err error
		switch name {
		case "Signature":
			c.Signature, err = someUtf8(a, &cp)
		case "SourceFile":
			c.SourceFile, err = someUtf8(a, &cp)
		case "InnerClasses":
			n, err := a.u2()
			if err != nil {
				return true, err
			}
			c.InnerClasses = make([]InnerClass, 0, a.capFor(int(n), 8))
			for range n {
				var ic InnerClass
				i, err := a.u2()
				if err == nil {
					ic.InnerClass, err = cp.ClassName(i)
				}
				if err == nil {
					if i, err = a.u2(); err == nil {
						ic.OuterClass, err = cp.optClassName(i)
					}
				}
				if err == nil {
					if i, err = a.u2(); err == nil {
						ic.InnerName, err = cp.optUtf8(i)
					}
				}
				if err == nil {
					ic.AccessFlags, err = a.u2()
				}
				if err != nil {
					return true, err
				}
				c.InnerClasses = append(c.InnerClasses, ic)
			}
		case "EnclosingMethod":
			var em EnclosingMethod
			i, err := a.u2()
			if err == nil {
				em.Class, err = cp.ClassName(i)
			}
			if err != nil {
				return true, err
			}
			m, err := a.u2()
			if err != nil {
				return true, err
			}
			if m != 0 {
				name, desc, err := cp.NameAndType(m)
				if err != nil {
					return true, err
				}
				em.Method = rsdebug.Some(NameAndDescriptor{name, desc})
			}
			c.EnclosingMethod = &em
		case "NestHost":
			var s string
			if s, err = classAt(a, &cp); err == nil {
				c.NestHost = rsdebug.Some(s)
			}
		case "NestMembers":
			c.NestMembers, err = classList(a, &cp)
		case "PermittedSubclasses":
			c.PermittedSubclasses, err = classList(a, &cp)
		case "Module":
			var m ModuleAttribute
			if m, err = parseModule(a, &cp); err == nil {
				c.Module = &m
			}
		case "ModulePackages":
			n, err := a.u2()
			if err != nil {
				return true, err
			}
			c.ModulePackages = make([]string, 0, a.capFor(int(n), 2))
			for range n {
				i, err := a.u2()
				if err != nil {
					return true, err
				}
				s, err := cp.PackageName(i)
				if err != nil {
					return true, err
				}
				c.ModulePackages = append(c.ModulePackages, s)
			}
		case "ModuleMainClass":
			var s string
			if s, err = classAt(a, &cp); err == nil {
				c.ModuleMainClass = rsdebug.Some(s)
			}
		case "Record":
			n, err := a.u2()
			if err != nil {
				return true, err
			}
			if err := a.fits(int(n), 6); err != nil {
				return true, err
			}
			comps := make([]RecordComponent, n)
			for i := range comps {
				if err := parseRecordComponent(a, &cp, &comps[i]); err != nil {
					return true, err
				}
			}
			c.RecordComponents = &comps
		case "Deprecated":
			c.Deprecated = true
		case "Synthetic":
			c.SyntheticAttribute = true
		default:
			return annotationsAttribute(&c.Annotations, name, a, &cp)
		}
		return true, err
	})
	if err != nil {
		return nil, err
	}
	return c, nil
}

func someUtf8(a *reader, cp *ConstantPool) (rsdebug.Opt[string], error) {
	i, err := a.u2()
	if err != nil {
		return rsdebug.Opt[string]{}, err
	}
	s, err := cp.Utf8(i)
	return rsdebug.Some(s), err
}

func classAt(a *reader, cp *ConstantPool) (string, error) {
	i, err := a.u2()
	if err != nil {
		return "", err
	}
	return cp.ClassName(i)
}

// parseAttributes calls handle for each attribute; attributes it does not consume are returned
// as raw attributes.
func parseAttributes(r *reader, cp *ConstantPool, handle func(name string, a *reader) (bool, error)) ([]RawAttribute, error) {
	n, err := r.u2()
	if err != nil {
		return nil, err
	}
	// Collected on the stack, then moved to the arena in one block (handlers may parse nested
	// attributes, of record components, into the arena meanwhile).
	var local [4]RawAttribute
	other := local[:0]
	if cp.st.depth == len(cp.st.bodies) {
		return nil, r.error("attributes nested too deeply")
	}
	body := &cp.st.bodies[cp.st.depth]
	cp.st.depth++
	defer func() { cp.st.depth-- }()
	for range n {
		nameIndex, err := r.u2()
		if err != nil {
			return nil, err
		}
		l, err := r.u4()
		if err != nil {
			return nil, err
		}
		if uint64(l) > uint64(len(r.data)-r.pos) {
			return nil, r.error("unexpected end of data reading " + uitoa(uint64(l)) + " bytes")
		}
		if *body, err = r.sub(int(l)); err != nil {
			return nil, err
		}
		name, err := cp.Utf8(nameIndex)
		if err != nil {
			return nil, err
		}
		consumed, err := handle(name, body)
		if err != nil {
			return nil, err
		}
		if !consumed {
			other = append(other, RawAttribute{Name: name, Data: body.data})
		}
	}
	if len(other) == 0 {
		return nil, nil
	}
	start := len(cp.st.attrs)
	cp.st.attrs = append(cp.st.attrs, other...)
	// Capped, so that later appends to the arena never write into this member's attributes.
	return cp.st.attrs[start:len(cp.st.attrs):len(cp.st.attrs)], nil
}

func uitoa(v uint64) string {
	var b [20]byte
	i := len(b)
	for {
		i--
		b[i] = byte('0' + v%10)
		v /= 10
		if v == 0 {
			return string(b[i:])
		}
	}
}

func parseModule(a *reader, cp *ConstantPool) (ModuleAttribute, error) {
	var m ModuleAttribute
	i, err := a.u2()
	if err != nil {
		return m, err
	}
	if m.Name, err = cp.ModuleName(i); err != nil {
		return m, err
	}
	if m.Flags, err = a.u2(); err != nil {
		return m, err
	}
	if i, err = a.u2(); err != nil {
		return m, err
	}
	if m.Version, err = cp.optUtf8(i); err != nil {
		return m, err
	}
	n, err := a.u2()
	if err != nil {
		return m, err
	}
	m.Requires = make([]ModuleRequires, 0, a.capFor(int(n), 6))
	for range n {
		var rq ModuleRequires
		i, err := a.u2()
		if err == nil {
			rq.Module, err = cp.ModuleName(i)
		}
		if err == nil {
			rq.Flags, err = a.u2()
		}
		if err == nil {
			if i, err = a.u2(); err == nil {
				rq.Version, err = cp.optUtf8(i)
			}
		}
		if err != nil {
			return m, err
		}
		m.Requires = append(m.Requires, rq)
	}
	exportsLike := func() ([]ModuleExports, error) {
		n, err := a.u2()
		if err != nil {
			return nil, err
		}
		out := make([]ModuleExports, 0, a.capFor(int(n), 6))
		for range n {
			var e ModuleExports
			i, err := a.u2()
			if err == nil {
				e.Package, err = cp.PackageName(i)
			}
			if err == nil {
				e.Flags, err = a.u2()
			}
			var k uint16
			if err == nil {
				k, err = a.u2()
			}
			if err != nil {
				return nil, err
			}
			e.To = make([]string, 0, a.capFor(int(k), 2))
			for range k {
				i, err := a.u2()
				if err != nil {
					return nil, err
				}
				s, err := cp.ModuleName(i)
				if err != nil {
					return nil, err
				}
				e.To = append(e.To, s)
			}
			out = append(out, e)
		}
		return out, nil
	}
	if m.Exports, err = exportsLike(); err != nil {
		return m, err
	}
	if m.Opens, err = exportsLike(); err != nil {
		return m, err
	}
	if m.Uses, err = classList(a, cp); err != nil {
		return m, err
	}
	if n, err = a.u2(); err != nil {
		return m, err
	}
	m.Provides = make([]ModuleProvides, 0, a.capFor(int(n), 4))
	for range n {
		service, err := classAt(a, cp)
		if err != nil {
			return m, err
		}
		impls, err := classList(a, cp)
		if err != nil {
			return m, err
		}
		m.Provides = append(m.Provides, ModuleProvides{service, impls})
	}
	return m, nil
}

func classList(a *reader, cp *ConstantPool) ([]string, error) {
	n, err := a.u2()
	if err != nil {
		return nil, err
	}
	out := make([]string, 0, a.capFor(int(n), 2))
	for range n {
		s, err := classAt(a, cp)
		if err != nil {
			return nil, err
		}
		out = append(out, s)
	}
	return out, nil
}

func nameAndDescriptor(r *reader, cp *ConstantPool) (name, desc string, err error) {
	i, err := r.u2()
	if err != nil {
		return "", "", err
	}
	if name, err = cp.Utf8(i); err != nil {
		return "", "", err
	}
	if i, err = r.u2(); err != nil {
		return "", "", err
	}
	desc, err = cp.Utf8(i)
	return name, desc, err
}

func parseField(r *reader, cp *ConstantPool, f *FieldInfo) error {
	var err error
	if f.AccessFlags, err = r.u2(); err != nil {
		return err
	}
	if f.Name, f.Descriptor, err = nameAndDescriptor(r, cp); err != nil {
		return err
	}
	f.OtherAttributes, err = parseAttributes(r, cp, func(name string, a *reader) (bool, error) {
		var err error
		switch name {
		case "Signature":
			f.Signature, err = someUtf8(a, cp)
		case "ConstantValue":
			var i uint16
			if i, err = a.u2(); err == nil {
				var c Constant
				if c, err = cp.Constant(i); err == nil {
					f.ConstantValue = &c
				}
			}
		case "Deprecated":
			f.Deprecated = true
		case "Synthetic":
			f.SyntheticAttribute = true
		default:
			return annotationsAttribute(&f.Annotations, name, a, cp)
		}
		return true, err
	})
	return err
}

func parseMethod(r *reader, cp *ConstantPool, m *MethodInfo) error {
	var err error
	if m.AccessFlags, err = r.u2(); err != nil {
		return err
	}
	if m.Name, m.Descriptor, err = nameAndDescriptor(r, cp); err != nil {
		return err
	}
	m.OtherAttributes, err = parseAttributes(r, cp, func(name string, a *reader) (bool, error) {
		var err error
		switch name {
		case "Signature":
			m.Signature, err = someUtf8(a, cp)
		case "Exceptions":
			m.Exceptions, err = classList(a, cp)
		case "MethodParameters":
			n, err := a.u1()
			if err != nil {
				return true, err
			}
			ps := make([]MethodParameter, 0, a.capFor(int(n), 4))
			for range n {
				var mp MethodParameter
				i, err := a.u2()
				if err == nil {
					mp.Name, err = cp.optUtf8(i)
				}
				if err == nil {
					mp.AccessFlags, err = a.u2()
				}
				if err != nil {
					return true, err
				}
				ps = append(ps, mp)
			}
			m.Parameters = &ps
		case "AnnotationDefault":
			var v ElementValue
			if v, err = parseElementValue(a, cp, 0); err == nil {
				m.AnnotationDefault = &v
			}
		case "RuntimeVisibleParameterAnnotations":
			var pa [][]Annotation
			if pa, err = parseParameterAnnotations(a, cp); err == nil {
				m.VisibleParameterAnnotations = &pa
			}
		case "RuntimeInvisibleParameterAnnotations":
			var pa [][]Annotation
			if pa, err = parseParameterAnnotations(a, cp); err == nil {
				m.InvisibleParameterAnnotations = &pa
			}
		case "Deprecated":
			m.Deprecated = true
		case "Synthetic":
			m.SyntheticAttribute = true
		case "Code":
			m.HasCode = true
			return false, nil
		default:
			return annotationsAttribute(&m.Annotations, name, a, cp)
		}
		return true, err
	})
	return err
}

func parseRecordComponent(r *reader, cp *ConstantPool, c *RecordComponent) error {
	var err error
	if c.Name, c.Descriptor, err = nameAndDescriptor(r, cp); err != nil {
		return err
	}
	c.OtherAttributes, err = parseAttributes(r, cp, func(name string, a *reader) (bool, error) {
		if name == "Signature" {
			var err error
			c.Signature, err = someUtf8(a, cp)
			return true, err
		}
		return annotationsAttribute(&c.Annotations, name, a, cp)
	})
	return err
}
