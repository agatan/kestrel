// A null check on a `var` property does not make it non-null for the next statement.
package connections

class Connection {
    fun close() {}
}

class Pool {
    var current: Connection? = null

    fun release() {
        if (current != null) {
            current.close()
            current = null
        }
    }
}
