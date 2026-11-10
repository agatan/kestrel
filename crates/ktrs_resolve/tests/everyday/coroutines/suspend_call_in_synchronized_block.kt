// A coroutine must not suspend while holding a monitor.
package locking

suspend fun flush(buffer: MutableList<String>) {}

class Buffer {
    private val lock = Any()
    private val lines = mutableListOf<String>()

    suspend fun drain() {
        synchronized(lock) {
            flush(lines)
        }
    }
}
