// The class has component1/component2, but they are not marked `operator`.
package geometry

class Point(val x: Int, val y: Int) {
    fun component1(): Int = x
    fun component2(): Int = y
}

fun distanceFromOrigin(point: Point): Int {
    val (x, y) = point
    return kotlin.math.abs(x) + kotlin.math.abs(y)
}
