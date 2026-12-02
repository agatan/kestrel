// Valid: `CharBuffer.get(index)` and `buffer[index]` resolve to the JDK's absolute get, not to the renamed `charAt`.
package text

import java.nio.CharBuffer

fun firstChar(buffer: CharBuffer): Char = buffer.get(0)

fun charAt(buffer: CharBuffer, index: Int): Char = buffer[buffer.position() + index]

fun asSequence(buffer: CharBuffer): CharSequence = buffer
