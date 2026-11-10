// The lambda is called from another execution context and must be `crossinline`.
package threads

inline fun runAsync(block: () -> Unit): Thread {
    val thread = Thread { block() }
    thread.start()
    return thread
}
