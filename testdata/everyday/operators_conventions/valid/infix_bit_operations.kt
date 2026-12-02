// Valid: bit operations are infix functions; `&&` and `||` are for Booleans.
package flags

const val READ = 1
const val WRITE = 2

fun canWrite(flags: Int): Boolean = (flags and WRITE) != 0 && (flags or READ) > 0 || flags.inv() == 0

fun mask(bits: Int): Long = (1L shl bits) - 1 xor 0L

fun both(a: Boolean, b: Boolean): Boolean = a and b or (a xor b)
