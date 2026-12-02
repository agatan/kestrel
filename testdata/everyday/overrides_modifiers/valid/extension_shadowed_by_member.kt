// Valid with warnings: extensions that a member of the receiver shadows (a function, a property, a function-typed property with `invoke`); extensions that differ from the member are not reported.
package shapes

class Circle(val radius: Double) {
    fun area(): Double = 3.14 * radius * radius
    val diameter: Double get() = radius * 2
    val onResize: () -> Unit = {}
    fun scale(factor: Double): Circle = Circle(radius * factor)
}

fun Circle.area(): Double = 0.0
val Circle.diameter: Double get() = 0.0
fun Circle.onResize() {}
fun Circle.scale(times: Double): Circle = this
fun Circle.scale(factor: Int): Circle = this
fun Circle?.area(scale: Int): Double = 0.0
fun Circle.toString(): String = "circle"
fun java.io.File.exists(): Boolean = false
