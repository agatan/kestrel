// The lambda is stored as a regular function and may run outside the coroutine.
package handlers.stored

suspend fun send(message: String) {}

suspend fun handlers(): List<(String) -> Unit> {
    val log: (String) -> Unit = { send(it) }
    return listOf(log)
}
