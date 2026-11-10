// Valid: String + anything, templates, toString().
package labels

fun label(index: Int, total: Long, done: Boolean): String {
    val text: String = "" + index + ". item of " + total
    return text + ' ' + done + " ${index + total}" + null
}
