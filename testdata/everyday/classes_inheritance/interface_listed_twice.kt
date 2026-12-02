// The same interface appears twice in the supertype list.
package streams

interface Closeable {
    fun close()
}

class FileStream : Closeable, AutoCloseable, Closeable {
    override fun close() {}
}
