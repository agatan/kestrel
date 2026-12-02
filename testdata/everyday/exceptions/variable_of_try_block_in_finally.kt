// The variable is declared inside the `try` block and does not exist in `finally`.
package connections

class Connection {
    fun query(sql: String): Int = sql.length
    fun close() {}
}

fun count(sql: String): Int {
    try {
        val connection = Connection()
        return connection.query(sql)
    } finally {
        connection.close()
    }
}
