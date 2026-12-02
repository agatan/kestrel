// A class reference is written without `::class`.
package events

import kotlin.reflect.KClass

annotation class Handles(val type: KClass<*>)

class Listener {
    @Handles(String)
    fun onText(text: String) {}
}
