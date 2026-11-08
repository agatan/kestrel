package headers.inferredsetters

private val secret = 1
private fun helper(): Int = secret
interface Handler {
    fun ack()
    fun nack(code: Int, cause: Throwable? = null)
}
