// One branch of the `when` forgets to assign the variable.
package labels.status

fun label(code: Int): String {
    val text: String
    when {
        code < 300 -> text = "ok"
        code < 400 -> println("redirect")
        else -> text = "error"
    }
    return text
}
