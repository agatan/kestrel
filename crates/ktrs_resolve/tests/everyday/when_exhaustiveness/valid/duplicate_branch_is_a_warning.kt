// Valid: a repeated branch condition is only a warning.
package http

fun reason(status: Int): String = when (status) {
    200 -> "OK"
    404 -> "Not Found"
    200 -> "Fine"
    else -> "Unknown"
}
