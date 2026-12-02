// Every way of opting in to implementing an interface that requires it.
package everyday.annotations

@RequiresOptIn(level = RequiresOptIn.Level.ERROR)
@Retention(AnnotationRetention.BINARY)
@Target(AnnotationTarget.CLASS, AnnotationTarget.FUNCTION, AnnotationTarget.PROPERTY)
annotation class InternalApi

@SubclassOptInRequired(InternalApi::class)
interface Plugin {
    fun name(): String
}

@InternalApi
class Marked : Plugin {
    override fun name(): String = "marked"
}

@OptIn(InternalApi::class)
class OptedIn : Plugin {
    override fun name(): String = "opted in"
}

@SubclassOptInRequired(InternalApi::class)
abstract class Propagating : Plugin

@OptIn(InternalApi::class)
fun create(): Plugin = object : Plugin {
    override fun name(): String = "anonymous"
}

fun use(plugin: Plugin, all: List<Plugin>): String = plugin.name() + all.size

@InternalApi
fun experimental(): Int = 1

@OptIn(InternalApi::class)
val value: Int = experimental()
