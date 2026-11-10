// A number is not a range: `0 until count` was intended.
package repeating

fun stars(count: Int): String {
    val builder = StringBuilder()
    for (i in count) {
        builder.append('*')
    }
    return builder.toString()
}
