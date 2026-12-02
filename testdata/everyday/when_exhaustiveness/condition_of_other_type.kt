// A String condition for an Int subject.
package http.codes

fun isRedirect(status: Int): Boolean = when (status) {
    301, 302 -> true
    "307" -> true
    else -> false
}
