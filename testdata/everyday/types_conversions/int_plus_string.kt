// Int has no `plus(String)`; the operands are in the wrong order for concatenation.
package labels

fun label(index: Int): String {
    val text: String = index + ". item"
    return text
}
