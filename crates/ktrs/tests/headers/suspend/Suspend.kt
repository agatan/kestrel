package headers.suspendfns

suspend fun fetch(url: String): ByteArray = ByteArray(0)
suspend fun <T> retry(times: Int, block: suspend () -> T): T = block()
suspend fun String.load(): List<String> = listOf(this)
suspend fun nothing() {}
suspend fun nullable(): Int? = null
interface Service {
    suspend fun call(request: String): String
    suspend fun withDefault(value: Int = 1): Long = value.toLong()
}
class Client : Service {
    override suspend fun call(request: String): String = request
    suspend fun <R : Any> map(transform: suspend (String) -> R): R = transform("x")
    val handler: suspend (Int) -> String = { it.toString() }
}
fun launch(block: suspend Client.() -> Unit): Unit = Unit
