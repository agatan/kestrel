// The array is spread into a named parameter that is not a vararg (the vararg is `parts`).
fun joinWithPrefix(prefix: String, vararg parts: String): String =
    prefix + parts.joinToString(separator = "/")

fun main() {
    val segments = arrayOf("usr", "local", "bin")
    println(joinWithPrefix(prefix = *segments, parts = arrayOf("x")))
}
