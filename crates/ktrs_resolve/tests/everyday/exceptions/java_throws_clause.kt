// Kotlin has no `throws` clause.
package files

import java.io.File
import java.io.IOException

fun read(path: String): String throws IOException {
    return File(path).readText()
}
