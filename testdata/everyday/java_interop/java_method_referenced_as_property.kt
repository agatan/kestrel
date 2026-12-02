// `length()` of java.io.File is a method.
package files

import java.io.File

fun isLarge(path: String): Boolean = File(path).length > 1_000_000
