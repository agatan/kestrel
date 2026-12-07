package metadata

// Port of core/metadata.jvm/src/org/jetbrains/kotlin/metadata/jvm/deserialization/BitEncoding.kt
// (Kotlin project, Apache License 2.0) via crates/kestrel_jvm/src/metadata/bit_encoding.rs:
// decoding of the d1 strings of @kotlin.Metadata into protobuf bytes.

import (
	"errors"
	"unicode/utf8"
)

const (
	utf8ModeMarker = 0
	mode8to7Marker = 0xFFFF
)

var errTruncated8to7 = errors.New("malformed Kotlin metadata: 8-to-7 encoded data truncated")

// appendUnits appends the UTF-16 code units of s, each truncated to a byte (`c.toByte()`).
func appendUnits(out []byte, s string) []byte {
	for i := 0; i < len(s); {
		c := s[i]
		if c < utf8.RuneSelf {
			out = append(out, c)
			i++
			continue
		}
		r, size := utf8.DecodeRuneInString(s[i:])
		i += size
		if r >= 0x10000 {
			r -= 0x10000
			out = append(out, byte(0xD800+(r>>10)), byte(0xDC00+(r&0x3FF)))
			continue
		}
		out = append(out, byte(r))
	}
	return out
}

// firstUnit is the first UTF-16 code unit of s, or -1 for an empty string.
func firstUnit(s string) int {
	if s == "" {
		return -1
	}
	r, size := utf8.DecodeRuneInString(s)
	if r >= 0x10000 {
		return 0xD800 + int((r-0x10000)>>10)
	}
	_ = size
	return int(r)
}

// DecodeBytes is BitEncoding.decodeBytes: d1 strings to bytes.
func DecodeBytes(data []string) ([]byte, error) {
	n := 0
	for _, s := range data {
		n += len(s)
	}
	out := make([]byte, 0, n)
	skipFirst := false
	mode8to7 := true
	if len(data) > 0 {
		switch firstUnit(data[0]) {
		case utf8ModeMarker:
			skipFirst, mode8to7 = true, false
		case mode8to7Marker:
			skipFirst = true
		}
	}
	for i, s := range data {
		if i == 0 && skipFirst {
			_, size := utf8.DecodeRuneInString(s)
			s = s[size:]
		}
		out = appendUnits(out, s)
	}
	if !mode8to7 {
		return out, nil
	}
	for i := range out {
		out[i] = (out[i] + 0x7f) & 0x7f
	}
	return decode7to8(out)
}

func decode7to8(data []byte) ([]byte, error) {
	resultLength := 7 * len(data) / 8
	result := make([]byte, resultLength)
	byteIndex, bit := 0, uint(0)
	for k := 0; k < resultLength; k++ {
		if byteIndex+1 >= len(data) {
			return nil, errTruncated8to7
		}
		first := uint32(data[byteIndex]) >> bit
		byteIndex++
		second := (uint32(data[byteIndex]) & ((1 << (bit + 1)) - 1)) << (7 - bit)
		result[k] = byte(first + second)
		if bit == 6 {
			byteIndex++
			bit = 0
		} else {
			bit++
		}
	}
	return result, nil
}
