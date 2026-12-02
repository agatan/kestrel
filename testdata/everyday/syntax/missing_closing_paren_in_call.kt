// An argument was added to the call and the closing parenthesis got lost.
package audit

class AuditLog {
    private val entries = mutableListOf<String>()

    fun record(actor: String, action: String) {
        entries.add(format(actor, action)
    }

    private fun format(actor: String, action: String): String = "$actor: $action"
}
