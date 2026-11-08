package headers.generics

open class Box<out T : CharSequence>(val value: T)
interface Sink<in T> { fun accept(value: T) }
class StringSink : Sink<String> { override fun accept(value: String) {} }
fun <T : Any> identity(value: T): T = value
fun <T> bounded(value: T): T where T : CharSequence, T : Comparable<T> = value
inline fun <reified T> isType(value: Any?): Boolean = value is T
fun String.extension(count: Int): String = repeat(count)
val String.extensionSize: Int get() = length
fun projected(values: List<out Number>): Map<String, List<Number?>> = emptyMap()
typealias TextBox = Box<String>
