// The delegate of a generic extension property keeps a value typed by the property's type parameter.
package everyday.properties

import kotlin.reflect.KProperty

class Cache<V> {
    var stored: V? = null

    operator fun getValue(thisRef: Any?, property: KProperty<*>): V? = stored
}

val <T> List<T>.cachedFirst: T? by Cache<T>()
