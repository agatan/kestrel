// A nested class referenced outside its outer class without the qualifier.
package http

class Response(val status: Int, val headers: List<Header>) {
    class Header(val name: String, val value: String)
}

fun contentType(response: Response): Header? = response.headers.firstOrNull { it.name == "Content-Type" }
