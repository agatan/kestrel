// The type of a constructor parameter was forgotten.
package shapes

class Circle(val name: String, val radius) {
    fun describe(): String = "$name has radius $radius"
}
