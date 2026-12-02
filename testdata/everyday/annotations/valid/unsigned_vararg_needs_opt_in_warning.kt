// Valid, with warnings: a `vararg` of an unsigned type is an unsigned array, which needs
// `@ExperimentalUnsignedTypes`.
fun checksum(vararg bytes: UByte): UInt = bytes.fold(0u) { acc, b -> acc + b }

fun header(): UInt = checksum(0xCAu, 0xFEu)
