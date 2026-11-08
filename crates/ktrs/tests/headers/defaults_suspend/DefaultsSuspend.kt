package headers.defaultssuspend

class Defaults(val name: String = "name") {
    fun call(count: Int = 1, suffix: String? = null): String = name
    suspend fun suspendCall(value: String): Int = value.length
}
fun defaultCall(value: Int = 1, text: String = "x"): String = text
suspend fun suspendTop(value: Int = 42): String = value.toString()
fun varargCall(prefix: String, vararg values: Long): String = prefix
