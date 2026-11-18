// Delegates of generic extension properties that keep nothing typed by the type parameter.
package everyday.properties

import kotlin.reflect.KProperty

class Counter<V> {
    var reads: Int = 0

    operator fun getValue(thisRef: List<V>, property: KProperty<*>): Int = thisRef.size + reads++
}

class Fixed(val value: Int) {
    operator fun getValue(thisRef: Any?, property: KProperty<*>): Int = value
}

val <T> List<T>.countedSize: Int by Counter<T>()

val <T> List<T>.fixed: Int by Fixed(1)

val List<String>.lazyJoined: String by lazy { "x" }
