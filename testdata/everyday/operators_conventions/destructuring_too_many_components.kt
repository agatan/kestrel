// A Pair has two components; three are requested.
package parsing

fun split(entry: String): Pair<String, String> {
    val index = entry.indexOf('=')
    return entry.substring(0, index) to entry.substring(index + 1)
}

fun describe(entry: String): String {
    val (key, value, comment) = split(entry)
    return "$key -> $value ($comment)"
}
