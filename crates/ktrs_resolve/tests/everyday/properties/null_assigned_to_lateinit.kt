// A lateinit property cannot be "un-initialized" with null.
package sessions

class Connection

class Session {
    lateinit var connection: Connection

    fun close() {
        connection = null
    }
}
