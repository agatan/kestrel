package headers.basic

open class Base(val name: String) {
    open fun size(): Int = name.length
    protected fun protectedApi(value: Long): Long = value
    internal fun internalApi(): String = name
    private fun hidden(): Int = 42
}
class Derived(name: String) : Base(name) {
    override fun size(): Int = 1
}
interface Service {
    fun abstractCall(value: Int): String
    fun defaultCall(): String = "default"
}
object Singleton { fun answer(): Int = 42 }
class WithCompanion {
    companion object { fun create(): WithCompanion = WithCompanion() }
}
fun inferred() = "inferred"
val inferredProperty = 42
