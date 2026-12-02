// The class has no `get` operator.
package grids

class Grid(private val cells: IntArray, private val width: Int) {
    fun cell(x: Int, y: Int): Int = cells[y * width + x]
}

fun corner(grid: Grid): Int = grid[0, 0]
