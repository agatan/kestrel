// The `when` returns in its branches but has no `else`.
package http

fun reason(status: Int): String {
    when (status) {
        200 -> return "OK"
        404 -> return "Not Found"
        500 -> return "Internal Server Error"
    }
}
