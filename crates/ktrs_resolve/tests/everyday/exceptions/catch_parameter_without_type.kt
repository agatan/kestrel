// The exception type of the catch clause is missing.
package retries

fun attempt(action: () -> Unit): Boolean {
    try {
        action()
        return true
    } catch (e) {
        return false
    }
}
