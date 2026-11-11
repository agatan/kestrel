// A function with a name is a declaration, not a value.
package handlers

val onError = fun report(message: String) {
    println("error: $message")
}
