// `use` needs a Closeable or AutoCloseable receiver.
package locking

class Lock {
    fun acquire() {}
    fun release() {}
}

fun <T> locked(lock: Lock, block: () -> T): T = lock.use { block() }
