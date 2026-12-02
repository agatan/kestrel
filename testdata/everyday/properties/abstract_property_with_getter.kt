// An abstract property that also has a getter body.
package shapes

abstract class Shape {
    abstract val area: Double
        get() = 0.0

    fun describe(): String = "area $area"
}
