// An abstract property cannot have a value.
package shapes

abstract class Shape {
    abstract val sides: Int = 0
    abstract fun area(): Double
}
