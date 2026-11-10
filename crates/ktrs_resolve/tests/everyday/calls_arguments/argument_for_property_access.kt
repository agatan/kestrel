// A property is invoked with an argument as if it were a function.
package matrix

class Grid(val width: Int, val height: Int) {
    val cells = IntArray(width * height)
}

fun firstCell(grid: Grid): Int = grid.cells(0)
