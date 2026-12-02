// A count is used as a condition, as in C.
package queue

class Mailbox(private val messages: List<String>) {
    fun hasMail(): Boolean {
        if (messages.size) {
            return true
        }
        return false
    }
}
