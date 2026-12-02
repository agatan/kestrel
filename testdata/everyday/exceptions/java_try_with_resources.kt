// Kotlin uses `use { }` instead of try-with-resources.
package reading

import java.io.BufferedReader
import java.io.FileReader

fun firstLine(path: String): String {
    try (val reader = BufferedReader(FileReader(path))) {
        return reader.readLine()
    }
}
