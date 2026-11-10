// Valid: companion members unqualified inside the class, nested classes qualified outside.
package http

class Response(val status: Int, val headers: List<Header>) {
    class Header(val name: String, val value: String)

    fun isOk(): Boolean = status == OK

    companion object {
        const val OK = 200
        fun empty(): Response = Response(OK, listOf(Header("Content-Length", "0")))
    }
}

fun contentType(response: Response): Response.Header? = response.headers.firstOrNull { it.name == "Content-Type" }

val ok = Response.OK
val emptyResponse = Response.empty()
