// An import was pasted below the first declaration.
package files

fun extension(name: String): String = name.substringAfterLast('.', "")

import java.io.File

fun sizeOf(path: String): Long = File(path).length()
