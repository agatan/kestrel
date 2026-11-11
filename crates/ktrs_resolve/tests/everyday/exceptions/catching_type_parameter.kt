// A type parameter that is not reified cannot be caught.
package retrying

fun <E : Exception> ignoring(action: () -> Unit) {
    try {
        action()
    } catch (e: E) {
        println("ignored: ${e.message}")
    }
}
