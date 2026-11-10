// Valid: decimal, hex and binary literals, underscores, suffixes, exponents, unsigned numbers.
package limits

const val MAX_FILE_SIZE = 9_999_999_999
const val MASK = 0xFF_FF
const val FLAGS = 0b1010_0101
const val TIMEOUT = 30_000L
const val RATE = 0.19
const val SMALL = 1.5e-3
const val RATIO = 2.5f
const val HALF = .5
const val UNSIGNED = 42u
const val BIG_UNSIGNED = 0xFFFF_FFFF_FFFFuL
const val MIN = -2147483648
const val BYTE: Byte = -128
const val NEGATIVE_LONG = -9223372036854775807L - 1

val sum = MAX_FILE_SIZE + MASK + FLAGS + TIMEOUT + (RATE + SMALL + RATIO + HALF).toInt() + UNSIGNED.toInt() + MIN + BYTE
val unsignedSum: ULong = BIG_UNSIGNED + UNSIGNED
