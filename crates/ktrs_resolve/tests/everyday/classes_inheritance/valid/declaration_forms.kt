// Valid constructor, delegation, generated-member and Java-superclass look-alikes.
interface Reader { fun read(): String = "ok" }
interface Writer { fun write(value: String) }
open class Parent(val id: Int = 0)
class Child : Parent(), Reader
class Secondary : Parent { constructor(id: Int) : super(id) }
class Wrapped(private val source: Reader) : Reader by source
abstract class Abstract : Parent() { abstract fun value(): String }
sealed interface State { data object Empty : State; data class Ready(val id: Int) : State }
enum class Format : Reader { TEXT; override fun read() = name }
annotation class Marker(val name: String)
@Marker("payload") data class Payload<T : CharSequence>(val text: T) : Reader
@JvmInline value class Key(val raw: String)
class Outer<T>(val value: T) { inner class Inner : Parent(); class Nested; companion object : Reader }
fun anonymous(): Reader = object : Parent(), Reader {}
typealias Alias = Parent
class AliasChild : Alias()
class JavaChild : java.util.ArrayList<String>()
