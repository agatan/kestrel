// An interface requires opt-in to be implemented; the implementations do not opt in.
package everyday.annotations

@RequiresOptIn
annotation class InternalApi

annotation class Plain

@SubclassOptInRequired(InternalApi::class)
interface Plugin {
    fun name(): String
}

class Logger : Plugin {
    override fun name(): String = "logger"
}

val anonymous: Plugin = object : Plugin {
    override fun name(): String = "anonymous"
}

@SubclassOptInRequired(Plain::class)
abstract class Extension

@SubclassOptInRequired(InternalApi::class)
class Closed
