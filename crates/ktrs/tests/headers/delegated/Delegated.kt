package headers.delegated

import kotlin.properties.Delegates
import kotlin.properties.ReadOnlyProperty
import kotlin.properties.ReadWriteProperty
import kotlin.reflect.KProperty

class Upper : ReadWriteProperty<Any?, String> {
    private var value = ""
    override fun getValue(thisRef: Any?, property: KProperty<*>): String = value
    override fun setValue(thisRef: Any?, property: KProperty<*>, value: String) { this.value = value.uppercase() }
}
class Constant<T>(private val value: T) {
    operator fun getValue(thisRef: Any?, property: KProperty<*>): T = value
}
class Settings(private val map: Map<String, Any?>, mutable: MutableMap<String, Any?>) {
    val host: String by map
    var port: Int by mutable
    var upper: String by Upper()
    val constant: Int by Constant(3)
    var vetoed: Int by Delegates.vetoable(0) { _, _, new -> new >= 0 }
    var notNull: String by Delegates.notNull()
    val alias: String by this::host
    private val hidden: String by map
}
object Global {
    val value: Long by Constant(1L)
}
val topDelegated: String by Constant("top")
var topNotNull: Double by Delegates.notNull()
fun readOnly(): ReadOnlyProperty<Any?, Int> = ReadOnlyProperty { _, _ -> 1 }
val viaFactory: Int by readOnly()
