// `plus` exists but is not marked `operator`.
package vectors

class Vector(val x: Double, val y: Double) {
    fun plus(other: Vector): Vector = Vector(x + other.x, y + other.y)
}

fun sum(a: Vector, b: Vector): Vector = a + b
