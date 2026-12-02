// Valid: the suspend call is in a suspend lambda that is only created inside the lock, and in a
// local suspend function declared there.
package locking

suspend fun flush(buffer: MutableList<String>) {}

fun startLater(block: suspend () -> Unit) {}

class Buffer {
    private val lock = Any()
    private val lines = mutableListOf<String>()

    suspend fun schedule() {
        synchronized(lock) {
            startLater { flush(lines) }
            suspend fun drainLater() {
                flush(lines)
            }
        }
    }
}
