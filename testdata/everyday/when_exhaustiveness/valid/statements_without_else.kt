// Valid: `when` statements over Int and String, and without subject, need no `else`.
package logging

fun log(status: Int, method: String, sink: MutableList<String>) {
    when (status) {
        200 -> sink.add("ok")
        404 -> sink.add("missing")
    }
    when (method) {
        "GET", "HEAD" -> sink.add("read")
    }
    when {
        status >= 500 -> sink.add("server error")
        status >= 400 -> sink.add("client error")
    }
    when (val length = method.length) {
        in 1..3 -> sink.add("short $length")
        !in 4..8 -> sink.add("long")
    }
}
