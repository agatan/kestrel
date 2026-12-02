// A data class declares component1 and copy with the signatures of its generated members.
package everyday.classkinds

data class Point(val x: Int, val y: Int) {
    fun component1(): Int = x

    fun copy(x: Int, y: Int): Point = Point(y, x)
}
