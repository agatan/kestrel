package zip

// Raw DEFLATE (RFC 1951) decoding of a whole entry into a buffer of its declared size. The
// output buffer is the window, so nothing is copied twice; input is read 8 bytes at a time into
// a 64-bit bit buffer and codes are decoded with two-level tables. Validation and error
// messages follow zlib's inflate (the decoder behind the JDK's java.util.zip.Inflater): the
// same streams are accepted and rejected.

import (
	"encoding/binary"
	"errors"
	"math/bits"
	"sync"
)

const (
	litlenBits = 10 // primary table index bits
	distBits   = 8
	// Upper bounds of primary plus subtables: each code longer than the primary bits adds at
	// most one subtable of 2^(15-bits) entries.
	litlenTableSize = 1<<litlenBits + 288<<(15-litlenBits)
	distTableSize   = 1<<distBits + 32<<(15-distBits)

	// Entry layout: bits 0-3 code length; bits 4-7 extra bits; bits 8-15 literal byte or
	// code-length symbol; bits 16-24 length base; bits 8-23 distance base. A subtable pointer has the
	// subtable's index bits in 0-3 and its offset in 8-23. An invalid code (an unused one of an
	// incomplete set, literal/length 286-287, distance 30-31) has its length, as zlib consumes
	// it before failing.
	entSub = 1 << 31
	entLit = 1 << 30
	entEOB = 1 << 29
	entBad = 1 << 28
)

var lengthBase = [29]uint16{3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258}
var lengthExtra = [29]uint8{0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0}
var distBase = [30]uint16{1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577}
var distExtra = [30]uint8{0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13}

// codeLengthOrder is the order of the code-length code lengths in a dynamic block header.
var codeLengthOrder = [19]uint8{16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15}

type tableKind uint8

const (
	kindCodeLengths tableKind = iota
	kindLitlen
	kindDist
)

func symbolEntry(kind tableKind, sym int) uint32 {
	switch kind {
	case kindCodeLengths:
		return uint32(sym) << 8
	case kindLitlen:
		switch {
		case sym < 256:
			return entLit | uint32(sym)<<8
		case sym == 256:
			return entEOB
		case sym < 286:
			return uint32(lengthBase[sym-257])<<16 | uint32(lengthExtra[sym-257])<<4
		}
		return entBad // 286 and 287
	}
	if sym < 30 {
		return uint32(distBase[sym])<<8 | uint32(distExtra[sym])<<4
	}
	return entBad // 30 and 31
}

// huffman is a decoding table: entries indexed by the next `bits` input bits (LSB first).
type huffman struct {
	bits    uint
	entries []uint32
}

var errOversubscribed = errors.New("over-subscribed")

// build fills t for the code lengths lens (0: symbol unused) into storage. Like zlib's
// inflate_table, an over-subscribed set is an error, and an incomplete one too except for a
// literal/length or distance code whose longest code has one bit (its unused codes decode as
// invalid). A set without any code decodes every input as invalid, except code lengths, which
// zlib then decodes as zero lengths of one bit.
func (t *huffman) build(storage []uint32, lens []uint8, kind tableKind, maxBits uint) error {
	var count [16]uint16
	for _, l := range lens {
		count[l]++
	}
	longest := uint(15)
	for longest > 0 && count[longest] == 0 {
		longest--
	}
	if longest == 0 {
		t.bits, t.entries = maxBits, storage[:1<<maxBits]
		fill := uint32(entBad | 1)
		if kind == kindCodeLengths {
			fill = 1 // symbol 0, one bit
		}
		for i := range t.entries {
			t.entries[i] = fill
		}
		return nil
	}
	left := 1
	for l := 1; l <= 15; l++ {
		left = left<<1 - int(count[l])
		if left < 0 {
			return errOversubscribed
		}
	}
	if left > 0 && (kind == kindCodeLengths || longest != 1) {
		return errOversubscribed // incomplete
	}
	// Symbols sorted by code length; canonical codes are then consecutive (zlib's
	// inflate_table): a code of length l is bit-reversed for LSB-first lookup.
	var offs [16]uint16
	for l, sum := 1, uint16(0); l <= 15; l++ {
		offs[l] = sum
		sum += count[l]
	}
	var sorted [320]uint16
	for sym, l := range lens {
		if l != 0 {
			sorted[offs[l]] = uint16(sym)
			offs[l]++
		}
	}
	// The primary table always has maxBits index bits, so that decoding masks with a constant.
	root := maxBits
	t.bits = root
	primary := uint32(1) << root
	entries := storage[:primary]
	if left > 0 {
		clear(entries) // incomplete: some entries stay unused
	}
	code, idx := uint32(0), 0
	end := primary // next free subtable entry
	subPrefix := ^uint32(0)
	var subBase, subBits uint32
	rem := count // codes of each length not yet placed
	for l := uint(1); l <= longest; l++ {
		for range count[l] {
			e := symbolEntry(kind, int(sorted[idx])) | uint32(l)
			idx++
			r := uint32(bits.Reverse16(uint16(code))) >> (16 - l)
			code++
			if l <= root {
				for i := r; i < primary; i += 1 << l {
					entries[i] = e
				}
				rem[l]--
				continue
			}
			if p := r & (primary - 1); p != subPrefix {
				// A new subtable, as large as the codes left with this prefix need.
				curr := l - root
				space := 1 << curr
				for curr+root < longest {
					space -= int(rem[curr+root])
					if space <= 0 {
						break
					}
					curr++
					space <<= 1
				}
				subPrefix, subBase, subBits = p, end, uint32(curr)
				end += 1 << curr
				entries = storage[:end]
				entries[p] = entSub | subBase<<8 | subBits
			}
			for i := r >> root; i < 1<<subBits; i += 1 << (l - root) {
				entries[subBase+i] = e
			}
			rem[l]--
		}
		code <<= 1
	}
	if left > 0 {
		// The one unused code of an incomplete one-bit set.
		for i, e := range entries {
			if e == 0 {
				entries[i] = entBad | 1
			}
		}
	}
	t.entries = entries
	return nil
}

var fixedLitlen, fixedDist huffman

func init() {
	var lens [288]uint8
	for i := range lens {
		switch {
		case i < 144:
			lens[i] = 8
		case i < 256:
			lens[i] = 9
		case i < 280:
			lens[i] = 7
		default:
			lens[i] = 8
		}
	}
	if err := fixedLitlen.build(make([]uint32, litlenTableSize), lens[:], kindLitlen, litlenBits); err != nil {
		panic(err)
	}
	var dl [32]uint8
	for i := range dl {
		dl[i] = 5
	}
	if err := fixedDist.build(make([]uint32, distTableSize), dl[:], kindDist, distBits); err != nil {
		panic(err)
	}
}

// decoder holds the tables of dynamic blocks (pooled: about 58 KB).
type decoder struct {
	litlenStore [litlenTableSize]uint32
	distStore   [distTableSize]uint32
	codesStore  [128]uint32
	lens        [286 + 30]uint8
}

var decoders = sync.Pool{New: func() any { return new(decoder) }}

// inflateError is a corrupt stream; produced is the output written so far.
type inflateError struct {
	msg      string
	produced int
}

func (e *inflateError) Error() string { return e.msg }

var (
	// errOverflow: the stream produces more than len(dst) bytes.
	errOverflow = errors.New("deflate stream longer than declared size")
	// errTruncated: the input ends before the final block does.
	errTruncated = errors.New("unexpected end of deflate stream")
)

// bitReader reads src LSB first. Bits above n in buf are the following input bits (or zero),
// so refilling may OR the same bytes in again.
type bitReader struct {
	src  []byte
	pos  int // next byte of src to load
	buf  uint64
	n    uint // valid bits in buf
	over int  // zero bytes loaded past the end of src
}

// refill makes at least 56 bits available.
func (b *bitReader) refill() error {
	if b.pos+8 <= len(b.src) {
		b.buf |= binary.LittleEndian.Uint64(b.src[b.pos:]) << b.n
		b.pos += int(63-b.n) >> 3
		b.n |= 56
		return nil
	}
	// The bits consumed so far must all be real input.
	if b.over > 0 && (b.pos+b.over)*8-int(b.n) > len(b.src)*8 {
		return errTruncated
	}
	for b.n <= 56 {
		if b.pos < len(b.src) {
			b.buf |= uint64(b.src[b.pos]) << b.n
			b.pos++
		} else {
			b.over++
		}
		b.n += 8
	}
	return nil
}

func (b *bitReader) take(n uint) uint32 {
	v := uint32(b.buf & (1<<n - 1))
	b.buf >>= n
	b.n -= n
	return v
}

// consumedBeyondEnd reports whether more bits were consumed than src holds.
func (b *bitReader) consumedBeyondEnd() bool {
	return (b.pos+b.over)*8-int(b.n) > len(b.src)*8
}

// inflate decodes the raw deflate stream src into dst, which must receive exactly len(dst)
// bytes. It returns errOverflow, errShort, errTruncated, or an *inflateError for a corrupt
// stream, each with the number of bytes written. Like zlib, a failure is reported only when
// every bit it depends on is input; one that reads past the end is a truncation.
func inflate(dst, src []byte) (int, error) {
	d := decoders.Get().(*decoder)
	defer decoders.Put(d)
	br := bitReader{src: src}
	o, err := d.blocks(&br, dst)
	if err != nil && !errors.Is(err, errTruncated) && br.consumedBeyondEnd() {
		err = errTruncated
	}
	return o, err
}

func (d *decoder) blocks(br *bitReader, dst []byte) (int, error) {
	o := 0
	for {
		if err := br.refill(); err != nil {
			return o, err
		}
		final := br.take(1)
		var litlen, dist *huffman
		var dyn [2]huffman
		switch br.take(2) {
		case 0:
			var err error
			if o, err = stored(br, dst, o); err != nil {
				return o, err
			}
			if final == 1 {
				return finish(br, dst, o)
			}
			continue
		case 1:
			litlen, dist = &fixedLitlen, &fixedDist
		case 2:
			if err := d.dynamic(br, &dyn[0], &dyn[1]); err != nil {
				return o, err
			}
			litlen, dist = &dyn[0], &dyn[1]
		default:
			return o, &inflateError{"invalid block type", o}
		}
		var err error
		if o, err = codes(br, dst, o, litlen, dist); err != nil {
			return o, err
		}
		if final == 1 {
			return finish(br, dst, o)
		}
	}
}

func finish(br *bitReader, dst []byte, o int) (int, error) {
	if br.consumedBeyondEnd() {
		return o, errTruncated
	}
	if o != len(dst) {
		return o, errShort
	}
	return o, nil
}

// errShort: the stream ends before len(dst) bytes.
var errShort = errors.New("short")

func stored(br *bitReader, dst []byte, o int) (int, error) {
	br.take(br.n & 7)
	// Rewind to the first unconsumed byte.
	at := br.pos + br.over - int(br.n/8)
	if at > len(br.src) {
		return o, errTruncated
	}
	src := br.src
	if len(src)-at < 4 {
		return o, errTruncated
	}
	n := int(binary.LittleEndian.Uint16(src[at:]))
	if uint16(n) != ^binary.LittleEndian.Uint16(src[at+2:]) {
		return o, &inflateError{"invalid stored block lengths", o}
	}
	at += 4
	// zlib copies what input and output allow: running out of output comes first.
	if avail := len(src) - at; min(avail, n) > len(dst)-o {
		return o + copy(dst[o:], src[at:]), errOverflow
	} else if avail < n {
		return o + copy(dst[o:], src[at:]), errTruncated
	}
	copy(dst[o:], src[at:at+n])
	*br = bitReader{src: src, pos: at + n}
	return o + n, nil
}

func corrupt(msg string) error { return &inflateError{msg: msg} }

func (d *decoder) dynamic(br *bitReader, litlen, dist *huffman) error {
	nlen := int(br.take(5)) + 257
	ndist := int(br.take(5)) + 1
	ncode := int(br.take(4)) + 4
	if nlen > 286 || ndist > 30 {
		return corrupt("too many length or distance symbols")
	}
	var cl [19]uint8
	for i := range ncode {
		if br.n < 3 {
			if err := br.refill(); err != nil {
				return err
			}
		}
		cl[codeLengthOrder[i]] = uint8(br.take(3))
	}
	var codes huffman
	if err := codes.build(d.codesStore[:], cl[:], kindCodeLengths, 7); err != nil {
		return corrupt("invalid code lengths set")
	}
	lens := d.lens[:nlen+ndist]
	mask := uint64(1)<<codes.bits - 1
	for i := 0; i < len(lens); {
		if br.n < 7+7 {
			if err := br.refill(); err != nil {
				return err
			}
		}
		e := codes.entries[br.buf&mask]
		br.take(uint(e & 15))
		sym := e >> 8 & 0xff
		if sym < 16 {
			lens[i] = uint8(sym)
			i++
			continue
		}
		var v uint8
		var rep int
		switch sym {
		case 16:
			rep = 3 + int(br.take(2))
			if i == 0 {
				return corrupt("invalid bit length repeat")
			}
			v = lens[i-1]
		case 17:
			rep = 3 + int(br.take(3))
		default:
			rep = 11 + int(br.take(7))
		}
		if i+rep > len(lens) {
			return corrupt("invalid bit length repeat")
		}
		for range rep {
			lens[i] = v
			i++
		}
	}
	if lens[256] == 0 {
		return corrupt("invalid code -- missing end-of-block")
	}
	if err := litlen.build(d.litlenStore[:], lens[:nlen], kindLitlen, litlenBits); err != nil {
		return corrupt("invalid literal/lengths set")
	}
	if err := dist.build(d.distStore[:], lens[nlen:], kindDist, distBits); err != nil {
		return corrupt("invalid distances set")
	}
	return nil
}

// fastSlack is the output room the fast loop keeps: a longest match plus a word of overcopy.
const fastSlack = 258 + 8

// codesFast is the inner loop while at least 8 input bytes and fastSlack output bytes remain:
// the bit buffer lives in registers and refills without branches, and matches are copied a
// word at a time (writing up to 7 bytes past their end, which later output overwrites). It
// returns ^o (negative) at the end of the block, else o with br updated for the careful loop.
func codesFast(br *bitReader, dst []byte, o int, litlen, dist *huffman) (int, error) {
	src, pos, buf, n := br.src, br.pos, br.buf, br.n
	const lmask, dmask = 1<<litlenBits - 1, 1<<distBits - 1
	const lbits, dbits = litlenBits, distBits
	// Fixed-size views (the tables' storage), so that masked lookups need no bounds check.
	lt := (*[litlenTableSize]uint32)(litlen.entries[:litlenTableSize])
	dt := (*[distTableSize]uint32)(dist.entries[:distTableSize])
	defer func() { br.pos, br.buf, br.n = pos, buf, n }()
	for pos <= len(src)-8 && o <= len(dst)-fastSlack {
		buf |= binary.LittleEndian.Uint64(src[pos:]) << n
		pos += int(63-n) >> 3
		n |= 56
		e := lt[buf&lmask]
		if e&entSub != 0 {
			e = lt[e>>8&0xffff+uint32(buf>>lbits)&(1<<(e&15)-1)]
		}
		buf >>= e & 15
		n -= uint(e & 15)
		if e&entLit != 0 {
			dst[o] = byte(e >> 8)
			o++
			// A second literal fits in the bits left (56 - 15 >= 15).
			e = lt[buf&lmask]
			if e&entSub != 0 {
				e = lt[e>>8&0xffff+uint32(buf>>lbits)&(1<<(e&15)-1)]
			}
			if e&entLit == 0 {
				continue
			}
			buf >>= e & 15
			n -= uint(e & 15)
			dst[o] = byte(e >> 8)
			o++
			continue
		}
		if e&entEOB != 0 {
			return ^o, nil
		}
		if e&entBad != 0 {
			return o, &inflateError{"invalid literal/length code", o}
		}
		extra := e >> 4 & 15
		length := int(e>>16&0x1ff) + int(buf&(1<<extra-1))
		buf >>= extra
		n -= uint(extra)
		e = dt[buf&dmask]
		if e&entSub != 0 {
			e = dt[e>>8&0xffff+uint32(buf>>dbits)&(1<<(e&15)-1)]
		}
		buf >>= e & 15
		n -= uint(e & 15)
		if e&entBad != 0 {
			return o, &inflateError{"invalid distance code", o}
		}
		extra = e >> 4 & 15
		distance := int(e>>8&0xffff) + int(buf&(1<<extra-1))
		buf >>= extra
		n -= uint(extra)
		if distance > o {
			return o, &inflateError{"invalid distance too far back", o}
		}
		from := o - distance
		switch {
		case distance >= 8:
			for i := 0; i < length; i += 8 {
				binary.LittleEndian.PutUint64(dst[o+i:], binary.LittleEndian.Uint64(dst[from+i:]))
			}
		case distance == 1:
			v := dst[from]
			for i := range length {
				dst[o+i] = v
			}
		default:
			for i := range length {
				dst[o+i] = dst[from+i]
			}
		}
		o += length
	}
	return o, nil
}

// codes decodes the compressed data of one block up to its end-of-block code.
func codes(br *bitReader, dst []byte, o int, litlen, dist *huffman) (int, error) {
	lmask := uint64(1)<<litlen.bits - 1
	dmask := uint64(1)<<dist.bits - 1
	lt, dt := litlen.entries, dist.entries
	lbits, dbits := litlen.bits, dist.bits
	o, err := codesFast(br, dst, o, litlen, dist)
	if err != nil || o < 0 {
		return ^o, err
	}
	for {
		// One symbol takes at most 15+5+15+13 = 48 bits.
		if br.n < 48 {
			if err := br.refill(); err != nil {
				return o, err
			}
		}
		e := lt[br.buf&lmask]
		if e&entSub != 0 {
			e = lt[e>>8&0xffff+uint32(br.buf>>lbits)&(1<<(e&15)-1)]
		}
		n := uint(e & 15)
		br.buf >>= n
		br.n -= n
		if e&entLit != 0 {
			if o >= len(dst) {
				return o, errOverflow
			}
			dst[o] = byte(e >> 8)
			o++
			continue
		}
		if e&entEOB != 0 {
			return o, nil
		}
		if e&entBad != 0 {
			return o, &inflateError{"invalid literal/length code", o}
		}
		length := int(e>>16&0x1ff) + int(br.take(uint(e>>4&15)))
		e = dt[br.buf&dmask]
		if e&entSub != 0 {
			e = dt[e>>8&0xffff+uint32(br.buf>>dbits)&(1<<(e&15)-1)]
		}
		n = uint(e & 15)
		br.buf >>= n
		br.n -= n
		if e&entBad != 0 {
			return o, &inflateError{"invalid distance code", o}
		}
		distance := int(e>>8&0xffff) + int(br.take(uint(e>>4&15)))
		if distance > o {
			return o, &inflateError{"invalid distance too far back", o}
		}
		if length > len(dst)-o {
			return o, errOverflow
		}
		from := o - distance
		if distance >= length {
			copy(dst[o:o+length], dst[from:from+length])
			o += length
			continue
		}
		end := o + length
		for o < end {
			o += copy(dst[o:end], dst[from:o])
		}
	}
}
