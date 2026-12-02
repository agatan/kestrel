// Mistake: componentN and getValue are properties of function type, not operator functions.
import kotlin.reflect.KProperty

class Point(val x: Int, val y: Int) {
    val component1: () -> Int = { x }

    operator fun component2(): Int = y
}

class Cached {
    val getValue: (Any?, KProperty<*>) -> Int = { _, _ -> 42 }
}

class Screen {
    val width: Int by Cached()
}

fun area(point: Point): Int {
    val (x, y) = point
    return x * y
}
