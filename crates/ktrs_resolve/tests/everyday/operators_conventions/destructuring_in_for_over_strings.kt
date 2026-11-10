// The elements are plain strings, not pairs.
package pairs

fun render(entries: List<String>): String {
    val builder = StringBuilder()
    for ((key, value) in entries) {
        builder.append(key).append('=').append(value)
    }
    return builder.toString()
}
