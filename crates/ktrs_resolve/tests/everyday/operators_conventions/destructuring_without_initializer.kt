// The destructuring declaration has no initializer; the values are assigned later.
package parsing.late

fun split(line: String): String {
    val (key, value)
    val parts = line.split("=")
    return parts[0] + parts[1]
}
