// Valid: the resource is declared before `try`, so `finally` sees it; a `var` assigned in `try` and `catch`.
package connections

class Connection {
    fun query(sql: String): Int = sql.length
    fun close() {}
}

fun count(sql: String): Int {
    val connection = Connection()
    try {
        return connection.query(sql)
    } finally {
        connection.close()
    }
}

fun attempts(action: () -> Unit): String {
    var outcome: String
    try {
        action()
        outcome = "ok"
    } catch (e: IllegalStateException) {
        outcome = e.message ?: "failed"
    }
    return outcome
}
