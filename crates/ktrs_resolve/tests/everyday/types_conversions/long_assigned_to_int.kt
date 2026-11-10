// A Long is narrowed without toInt().
package files

import java.io.File

fun sizeInKilobytes(file: File): Int {
    val kilobytes: Int = file.length() / 1024
    return kilobytes
}
