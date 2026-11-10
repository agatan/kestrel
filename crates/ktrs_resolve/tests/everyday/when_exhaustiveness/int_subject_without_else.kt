// A `when` over an Int used as a value needs `else`.
package http

fun reason(status: Int): String = when (status) {
    200 -> "OK"
    404 -> "Not Found"
    500 -> "Internal Server Error"
}
