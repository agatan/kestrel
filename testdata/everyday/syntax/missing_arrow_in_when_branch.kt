// A new `when` branch was added without the arrow.
package http

fun describe(status: Int): String = when (status) {
    200 -> "ok"
    201 -> "created"
    404 "not found"
    else -> "unknown"
}
