// Valid: a delegate class with getValue and setValue operators, also via an extension.
package prefs

import kotlin.reflect.KProperty

class Preference(private val default: String) {
    private var current: String? = null

    operator fun getValue(thisRef: Any?, property: KProperty<*>): String = current ?: default

    operator fun setValue(thisRef: Any?, property: KProperty<*>, value: String) {
        current = "${property.name}=$value"
    }
}

class Flag(val on: Boolean)

operator fun Flag.getValue(thisRef: Any?, property: KProperty<*>): Boolean = on

class Settings {
    var theme: String by Preference("light")
    val beta: Boolean by Flag(true)
}
