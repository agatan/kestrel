package headers.datavalue

data class User(val id: Long, val name: String = "anon", var tags: List<String> = emptyList()) {
    val display: String get() = "$id:$name"
    fun withName(other: String): User = copy(name = other)
}
data class Pair2<out A, out B>(val first: A, val second: B)
data class Empty(val flag: Boolean)
@JvmInline
value class Meters(val value: Double) {
    operator fun plus(other: Meters): Double = value + other.value
}
@JvmInline
value class Name(private val raw: String)
data object Singleton
