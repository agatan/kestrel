// The implementation of an interface method lacks the `override` modifier.
package handlers

interface Handler {
    fun handle(request: String): String
}

class EchoHandler : Handler {
    fun handle(request: String): String = request
}
