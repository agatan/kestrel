// Valid: classes declaring plus, minus, get, set, invoke, contains, compareTo, iterator, unaryMinus, inc.
package vectors

class Vector(val x: Double, val y: Double) : Comparable<Vector> {
    operator fun plus(other: Vector): Vector = Vector(x + other.x, y + other.y)
    operator fun unaryMinus(): Vector = Vector(-x, -y)
    operator fun times(factor: Double): Vector = Vector(x * factor, y * factor)
    operator fun get(index: Int): Double = if (index == 0) x else y
    operator fun contains(value: Double): Boolean = value == x || value == y
    operator fun invoke(scale: Double): Vector = this * scale
    operator fun inc(): Vector = Vector(x + 1, y + 1)
    override fun compareTo(other: Vector): Int = (x * x + y * y).compareTo(other.x * other.x + other.y * other.y)
}

class Grid(private val cells: IntArray, private val width: Int) : Iterable<Int> {
    operator fun get(x: Int, y: Int): Int = cells[y * width + x]
    operator fun set(x: Int, y: Int, value: Int) { cells[y * width + x] = value }
    override fun iterator(): Iterator<Int> = cells.iterator()
}

operator fun Vector.minus(other: Vector): Vector = this + -other

fun demo(a: Vector, b: Vector, grid: Grid): Boolean {
    var c = a + b - a(2.0)
    c++
    grid[0, 0] = grid[1, 1] + 1
    grid[0, 1] += 2
    for (cell in grid) println(cell)
    return c > a && a[0] in b && c >= b && 1.0 !in c
}
