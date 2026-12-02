// The extension is declared for String, not for Int.
package formatting

fun String.padded(width: Int): String = padStart(width, '0')

fun invoiceNumber(sequence: Int): String = "INV-" + sequence.padded(6)
