// Package jimage reads the JDK runtime image ($JAVA_HOME/lib/modules), which kotlinc reads
// through the jrt: file system for JDK 9+: the port of crates/kestrel_jvm/src/jimage.rs,
// implemented from the documented layout.
//
//	header   u4 magic 0xCAFEDADA, u4 version (major << 16 | minor), u4 flags,
//	         u4 resource_count, u4 table_length, u4 locations_size, u4 strings_size
//	index    s4 redirect[table_length], u4 offsets[table_length],
//	         u1 locations[locations_size], u1 strings[strings_size]
//	content  resources, addressed relative to the end of the index
//
// Integers use the image's byte order (from the magic). A location is a run of attributes
// (kind << 3 | (len - 1)) followed by len big-endian value bytes, ended by kind 0. Lookup hashes
// the UTF-8 name with h = (h * 0x01000193) ^ byte (seed 0x01000193, 31 bits); redirect[h % n]
// is -1 - index (direct), a positive seed to rehash with, or 0 (absent); every hit is checked
// against the location's name. The pseudo-modules packages and modules hold jrt directory
// metadata and are skipped. Compressed resources (jlink --compress) carry 29-byte headers
// (magic 0xCAFEFAFA); the zip decompressor is supported, compact-cp is reported as an error.
package jimage

import (
	"bytes"
	"compress/zlib"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"os"
	"sync/atomic"
	"syscall"
	"unicode/utf8"

	"github.com/agatan/kestrel/internal/jvm/classfile"
	"github.com/agatan/kestrel/internal/jvm/zip"
)

const (
	magic                = 0xCAFEDADA
	headerSize           = 28
	hashMultiplier       = 0x01000193
	compressedMagic      = 0xCAFEFAFA
	compressedHeaderSize = 29

	attrEnd          = 0
	attrModule       = 1
	attrParent       = 2
	attrBase         = 3
	attrExtension    = 4
	attrOffset       = 5
	attrCompressed   = 6
	attrUncompressed = 7
	attrCount        = 8
)

// IsJImage reports whether the file at path starts with the jimage magic.
func IsJImage(path string) (bool, error) {
	f, err := os.Open(path)
	if err != nil {
		return false, err
	}
	defer f.Close()
	var m [4]byte
	if _, err := io.ReadFull(f, m[:]); err != nil {
		if err == io.EOF || err == io.ErrUnexpectedEOF {
			return false, nil
		}
		return false, err
	}
	return binary.LittleEndian.Uint32(m[:]) == magic || binary.BigEndian.Uint32(m[:]) == magic, nil
}

type location struct{ attrs [attrCount]uint64 }

type module struct {
	name       string
	moduleInfo int64 // location index, -1 when absent
}

// Image is an open runtime image. It is safe for concurrent use.
type Image struct {
	path                                        string
	data                                        []byte
	order                                       binary.ByteOrder
	tableLength                                 uint32
	redirectStart, offsetsStart, locationsStart int
	stringsStart, stringsSize, contentStart     int
	index                                       *zip.NameIndex
	modules                                     []module
	moduleByName                                map[string]int
	packageModule                               map[string]int
	// descriptors are the parsed Module attributes by module index (ModuleDescriptor; nil:
	// not parsed yet).
	descriptors []atomic.Pointer[moduleDescriptor]
}

type moduleDescriptor struct {
	attr *classfile.ModuleAttribute
	err  error
}

func (im *Image) bad(reason string) error {
	return &zip.Error{Path: im.path, Reason: "jimage: " + reason}
}

// Open maps and indexes the image at path.
func Open(path string) (*Image, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	st, err := f.Stat()
	if err != nil {
		return nil, err
	}
	im := &Image{path: path}
	if st.Size() < headerSize {
		return nil, im.bad("file too small")
	}
	data, err := syscall.Mmap(int(f.Fd()), 0, int(st.Size()), syscall.PROT_READ, syscall.MAP_SHARED)
	if err != nil {
		return nil, fmt.Errorf("mmap %s: %w", path, err)
	}
	if err := im.init(data); err != nil {
		return nil, errors.Join(err, syscall.Munmap(data))
	}
	return im, nil
}

func (im *Image) Close() error { return syscall.Munmap(im.data) }

func (im *Image) init(data []byte) error {
	im.data = data
	if len(data) < headerSize {
		return im.bad("file too small")
	}
	switch {
	case binary.LittleEndian.Uint32(data) == magic:
		im.order = binary.LittleEndian
	case binary.BigEndian.Uint32(data) == magic:
		im.order = binary.BigEndian
	default:
		return im.bad("bad magic")
	}
	version := im.u4(4)
	if major, minor := version>>16, version&0xFFFF; major != 1 || minor != 0 {
		return im.bad(fmt.Sprintf("unsupported version %d.%d", major, minor))
	}
	im.tableLength = im.u4(16)
	locationsSize, stringsSize := int(im.u4(20)), int(im.u4(24))
	im.redirectStart = headerSize
	im.offsetsStart = im.redirectStart + int(im.tableLength)*4
	im.locationsStart = im.offsetsStart + int(im.tableLength)*4
	im.stringsStart = im.locationsStart + locationsSize
	im.stringsSize = stringsSize
	im.contentStart = im.stringsStart + stringsSize
	if im.contentStart > len(data) || im.stringsStart < im.locationsStart {
		return im.bad("index exceeds file")
	}
	return im.buildIndex()
}

func (im *Image) u4(at int) uint32 { return im.order.Uint32(im.data[at:]) }

// maxNameLen bounds one resource name (module, parent, base, extension together).
const maxNameLen = 1 << 16

func (im *Image) buildIndex() error {
	var b zip.NameIndexBuilder
	im.moduleByName = map[string]int{}
	im.packageModule = map[string]int{}
	// Locations share their strings (every class of a package has the same module and parent
	// string): each offset is decoded once, so a crafted table cannot repeat a long decode.
	strs := map[uint64]string{}
	str := func(off uint64) (string, error) {
		if s, ok := strs[off]; ok {
			return s, nil
		}
		s, err := im.string(off)
		if err != nil {
			return "", err
		}
		if len(s) > maxNameLen {
			return "", im.bad(fmt.Sprintf("string at %d longer than %d bytes", off, maxNameLen))
		}
		strs[off] = s
		return s, nil
	}
	for i := uint32(0); i < im.tableLength; i++ {
		loc, err := im.location(i)
		if err != nil {
			return err
		}
		mod, err := str(loc.attrs[attrModule])
		if err != nil {
			return err
		}
		if mod == "" || mod == "packages" || mod == "modules" {
			continue
		}
		parent, err := str(loc.attrs[attrParent])
		if err != nil {
			return err
		}
		base, err := str(loc.attrs[attrBase])
		if err != nil {
			return err
		}
		ext, err := str(loc.attrs[attrExtension])
		if err != nil {
			return err
		}
		rel := relativeName(parent, base, ext)
		m, ok := im.moduleByName[mod]
		if !ok {
			m = len(im.modules)
			im.moduleByName[mod] = m
			im.modules = append(im.modules, module{name: mod, moduleInfo: -1})
		}
		if rel == "module-info.class" {
			im.modules[m].moduleInfo = int64(i)
			continue
		}
		if parent != "" {
			if _, ok := im.packageModule[parent]; !ok {
				im.packageModule[parent] = m
			}
		}
		if err := b.AddFile(rel, i, 0); err != nil {
			return im.bad(err.Error())
		}
	}
	im.index = b.Build()
	im.descriptors = make([]atomic.Pointer[moduleDescriptor], len(im.modules))
	return nil
}

func (im *Image) string(offset uint64) (string, error) {
	if offset >= uint64(im.stringsSize) {
		return "", im.bad(fmt.Sprintf("string offset %d out of range", offset))
	}
	rest := im.data[im.stringsStart+int(offset) : im.stringsStart+im.stringsSize]
	end := bytes.IndexByte(rest, 0)
	if end < 0 {
		return "", im.bad("unterminated string")
	}
	s, ok := classfile.DecodeModifiedUTF8(rest[:end])
	if !ok {
		return "", im.bad("malformed string")
	}
	return s, nil
}

func (im *Image) location(index uint32) (location, error) {
	var loc location
	if index >= im.tableLength {
		return loc, im.bad(fmt.Sprintf("location index %d out of range", index))
	}
	pos := int(im.u4(im.offsetsStart + int(index)*4))
	locations := im.data[im.locationsStart:im.stringsStart]
	for {
		if pos >= len(locations) {
			return loc, im.bad("location runs past table")
		}
		b := locations[pos]
		kind := b >> 3
		if kind == attrEnd {
			return loc, nil
		}
		if kind >= attrCount {
			return loc, im.bad(fmt.Sprintf("invalid location attribute kind %d", kind))
		}
		n := int(b&7) + 1
		if pos+1+n > len(locations) {
			return loc, im.bad("location runs past table")
		}
		var v uint64
		for _, c := range locations[pos+1 : pos+1+n] {
			v = v<<8 | uint64(c)
		}
		loc.attrs[kind] = v
		pos += 1 + n
	}
}

func (im *Image) fullName(loc *location) (string, error) {
	var parts [4]string
	for i, a := range [4]int{attrModule, attrParent, attrBase, attrExtension} {
		s, err := im.string(loc.attrs[a])
		if err != nil {
			return "", err
		}
		parts[i] = s
	}
	rel := relativeName(parts[1], parts[2], parts[3])
	if parts[0] == "" {
		return rel, nil
	}
	return "/" + parts[0] + "/" + rel, nil
}

// FindLocation is the location of a full resource name (/module/pkg/Name.class).
func (im *Image) FindLocation(name string) (uint32, bool, error) {
	n := im.tableLength
	if n == 0 {
		return 0, false, nil
	}
	h := hash(name, hashMultiplier)
	redirect := int32(im.u4(im.redirectStart + int(h%n)*4))
	var index uint32
	switch {
	case redirect < 0:
		index = uint32(-1 - redirect)
	case redirect > 0:
		index = hash(name, uint32(redirect)) % n
	default:
		return 0, false, nil
	}
	if index >= n {
		return 0, false, im.bad(fmt.Sprintf("redirect to %d out of range", index))
	}
	loc, err := im.location(index)
	if err != nil {
		return 0, false, err
	}
	full, err := im.fullName(&loc)
	if err != nil {
		return 0, false, err
	}
	return index, full == name, nil
}

// ReadLocation is the content of a resource: uncompressed resources share the image mapping,
// so the bytes are read-only.
func (im *Image) ReadLocation(index uint32) ([]byte, error) {
	loc, err := im.location(index)
	if err != nil {
		return nil, err
	}
	offset, compressed, uncompressed := loc.attrs[attrOffset], loc.attrs[attrCompressed], loc.attrs[attrUncompressed]
	stored := uncompressed
	if compressed != 0 {
		stored = compressed
	}
	start := uint64(im.contentStart) + offset
	if start < offset || start > uint64(len(im.data)) || stored > uint64(len(im.data))-start {
		return nil, im.bad(fmt.Sprintf("resource at location %d out of bounds", index))
	}
	content := im.data[start : start+stored]
	if compressed == 0 {
		return content, nil
	}
	// Decompression only reads its input: the first round reads the mapping directly.
	current := content
	for len(current) >= compressedHeaderSize && im.order.Uint32(current) == compressedMagic {
		if current, err = im.decompressOne(current); err != nil {
			return nil, err
		}
	}
	return current, nil
}

func (im *Image) decompressOne(content []byte) ([]byte, error) {
	a, b := uint64(im.order.Uint32(content[12:])), uint64(im.order.Uint32(content[16:]))
	size := b<<32 | a
	if im.order == binary.BigEndian {
		size = a<<32 | b
	}
	decompressor, err := im.string(uint64(im.order.Uint32(content[20:])))
	if err != nil {
		return nil, err
	}
	payload := content[compressedHeaderSize:]
	if decompressor != "zip" {
		return nil, &zip.Error{Path: im.path, Entry: fmt.Sprintf("jimage resource compressed with %q", decompressor), Reason: "unsupported compression method 0"}
	}
	if size > zip.MaxEntrySize || size > uint64(len(payload))*1100+1024 {
		return nil, im.bad(fmt.Sprintf("impossible uncompressed size %d", size))
	}
	zr, err := zlib.NewReader(bytes.NewReader(payload))
	if err != nil {
		return nil, im.bad("zip resource: " + err.Error())
	}
	out := make([]byte, size)
	n, err := io.ReadFull(zr, out)
	if err != nil && err != io.ErrUnexpectedEOF {
		return nil, im.bad("zip resource: " + err.Error())
	}
	if uint64(n) != size {
		return nil, im.bad(fmt.Sprintf("zip resource inflated to %d bytes, expected %d", n, size))
	}
	// The stream must end here (which also checks its Adler-32).
	var probe [1]byte
	if k, err := zr.Read(probe[:]); k != 0 || err != io.EOF {
		if err != nil && err != io.EOF {
			return nil, im.bad("zip resource: " + err.Error())
		}
		return nil, im.bad(fmt.Sprintf("zip resource longer than %d bytes", size))
	}
	return out, nil
}

func (im *Image) Path() string          { return im.path }
func (im *Image) Index() *zip.NameIndex { return im.index }

// Modules is the module names in image order.
func (im *Image) Modules() []string {
	out := make([]string, len(im.modules))
	for i, m := range im.modules {
		out[i] = m.name
	}
	return out
}

// PackageModule is the module of a package (internal form).
func (im *Image) PackageModule(pkg string) (string, bool) {
	m, ok := im.packageModule[pkg]
	if !ok {
		return "", false
	}
	return im.modules[m].name, true
}

// ModuleInfoBytes is the module-info.class of a module (read-only: it may share the image
// mapping).
func (im *Image) ModuleInfoBytes(mod string) ([]byte, bool, error) {
	m, ok := im.moduleByName[mod]
	if !ok || im.modules[m].moduleInfo < 0 {
		return nil, false, nil
	}
	b, err := im.ReadLocation(uint32(im.modules[m].moduleInfo))
	return b, err == nil, err
}

// ModuleDescriptor is the Module attribute of a module's module-info.class, parsed once per
// module (every class lookup of the JDK asks whether its package is exported). The attribute is
// shared by all callers: read it, never modify it.
func (im *Image) ModuleDescriptor(mod string) (*classfile.ModuleAttribute, error) {
	m, ok := im.moduleByName[mod]
	if !ok {
		return nil, nil
	}
	if d := im.descriptors[m].Load(); d != nil {
		return d.attr, d.err
	}
	attr, err := im.parseModuleDescriptor(mod)
	im.descriptors[m].Store(&moduleDescriptor{attr, err})
	return attr, err
}

func (im *Image) parseModuleDescriptor(mod string) (*classfile.ModuleAttribute, error) {
	b, ok, err := im.ModuleInfoBytes(mod)
	if err != nil || !ok {
		return nil, err
	}
	c, err := classfile.Parse(b)
	if err != nil {
		return nil, fmt.Errorf("/%s/module-info.class: %w", mod, err)
	}
	if c.Module == nil {
		return nil, nil
	}
	return c.Module, nil
}

// ModuleGraphOfSourceModule is the modules readable from a source module requiring requires:
// those, java.base, and everything they require transitively.
func (im *Image) ModuleGraphOfSourceModule(requires []string) (map[string]bool, error) {
	visited := map[string]bool{"java.base": true}
	for _, r := range requires {
		visited[r] = true
	}
	stack := append([]string(nil), requires...)
	for len(stack) > 0 {
		mod := stack[len(stack)-1]
		stack = stack[:len(stack)-1]
		d, err := im.ModuleDescriptor(mod)
		if err != nil {
			return nil, err
		}
		if d == nil {
			continue
		}
		for _, r := range d.Requires {
			if r.Flags&classfile.ModuleTransitive != 0 && !visited[r.Module] {
				visited[r.Module] = true
				stack = append(stack, r.Module)
			}
		}
	}
	return visited, nil
}

// IsPackageExported: whether pkg's module exports it (to: "" means unqualified only); ok is
// false when no module of the image has the package.
func (im *Image) IsPackageExported(pkg, to string) (exported, ok bool, err error) {
	mod, ok := im.PackageModule(pkg)
	if !ok {
		return false, false, nil
	}
	d, err := im.ModuleDescriptor(mod)
	if err != nil {
		return false, true, err
	}
	return d != nil && d.ExportsPackage(pkg, to), true, nil
}

func relativeName(parent, base, ext string) string {
	s := base
	if parent != "" {
		s = parent + "/" + base
	}
	if ext != "" {
		s += "." + ext
	}
	return s
}

// hash is ImageStringsReader.hashCode: over the modified UTF-8 of each UTF-16 char of name
// (NUL as C0 80, a supplementary character as two 3-byte surrogates), the bytes the image's
// strings table holds. Invalid UTF-8 bytes hash as themselves.
func hash(name string, seed uint32) uint32 {
	h := seed
	mix := func(b byte) { h = h*hashMultiplier ^ uint32(b) }
	unit := func(u rune) {
		switch {
		case u == 0:
			mix(0xC0)
			mix(0x80)
		case u < 0x80:
			mix(byte(u))
		case u < 0x800:
			mix(byte(0xC0 | u>>6))
			mix(byte(0x80 | u&0x3F))
		default:
			mix(byte(0xE0 | u>>12))
			mix(byte(0x80 | u>>6&0x3F))
			mix(byte(0x80 | u&0x3F))
		}
	}
	for i := 0; i < len(name); {
		c := name[i]
		if c != 0 && c < utf8.RuneSelf {
			mix(c)
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(name[i:])
		if r == utf8.RuneError && size == 1 {
			mix(c)
			i++
			continue
		}
		i += size
		if r >= 0x10000 {
			r -= 0x10000
			unit(0xD800 + r>>10)
			unit(0xDC00 + r&0x3FF)
			continue
		}
		unit(r)
	}
	return h & 0x7FFFFFFF
}
