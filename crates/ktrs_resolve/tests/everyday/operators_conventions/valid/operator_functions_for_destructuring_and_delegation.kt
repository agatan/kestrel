// Valid look-alike: componentN and getValue are operator functions; a property of function type is called explicitly.
import kotlin.reflect.KProperty

class Point(val x: Int, val y: Int) {
    val first: () -> Int = { x }

    operator fun component1(): Int = first()

    operator fun component2(): Int = y
}

class Cached {
    operator fun getValue(thisRef: Any?, property: KProperty<*>): Int = 42
}

class Screen {
    val width: Int by Cached()
}

fun area(point: Point): Int {
    val (x, y) = point
    return x * y
}
