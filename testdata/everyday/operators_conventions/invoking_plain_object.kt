// The object is not a function and declares no `invoke`.
package handlers

class Handler(val name: String) {
    fun handle(request: String): String = "$name: $request"
}

fun dispatch(handler: Handler, request: String): String = handler(request)
