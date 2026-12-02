// `null` fits several overloads of StringBuilder.append.
package rendering

fun render(title: String?): String {
    val builder = StringBuilder()
    builder.append(null)
    builder.append(title)
    return builder.toString()
}
