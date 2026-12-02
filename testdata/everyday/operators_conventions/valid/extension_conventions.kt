// Valid: iterator, componentN, get and set provided by extension operators; nested indexed access and assignment.
package grids

class Grid(val width: Int, val height: Int) {
    val cells = IntArray(width * height)
}

operator fun Grid.get(x: Int, y: Int): Int = cells[y * width + x]
operator fun Grid.set(x: Int, y: Int, value: Int) {
    cells[y * width + x] = value
}
operator fun Grid.iterator(): Iterator<Int> = cells.iterator()
operator fun Grid.component1(): Int = width
operator fun Grid.component2(): Int = height

fun fill(grid: Grid): Int {
    val (width, height) = grid
    for (y in 0 until height) {
        for (x in 0 until width) {
            grid[x, y] = x + y
            grid[x, y] += 1
        }
    }
    var sum = 0
    for (cell in grid) sum += cell
    val rows = Array(height) { IntArray(width) }
    rows[0][0] = grid[0, 0]
    rows[0][0]++
    return sum + rows[0][0]
}

fun pairs(grids: List<Grid>?): List<Int> {
    val result = mutableListOf<Int>()
    for ((width, height) in grids.orEmpty()) result += width * height
    grids?.forEach { (width, _) -> result += width }
    if (grids != null) {
        for (grid in grids) result += grid[0, 0]
    }
    return result
}
