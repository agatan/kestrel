// A numeric status is compared with a string literal.
package http

class Response(val status: Int, val body: String)

fun isOk(response: Response): Boolean = response.status == "200"
