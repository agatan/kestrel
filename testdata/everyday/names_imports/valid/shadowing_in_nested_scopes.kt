// The same name declared again in a nested block, a lambda, a loop or a catch clause shadows; it is no redeclaration.
data class Point(val x: Int, val y: Int)

fun shadows(points: List<Point>, limit: Int): Int {
    val x = limit
    var sum = 0
    if (x > 0) {
        val x = x * 2
        sum += x
    } else {
        val y = 1
        sum += y
    }
    for (point in points) {
        val point = Point(point.x + 1, point.y)
        val (x, y) = point
        sum += x + y
    }
    points.forEach { (x, y) ->
        val limit = x + y
        sum += limit
    }
    points.forEach { (x, _) -> sum += x }
    val (_, _) = points.first()
    val y = try {
        points.first().y
    } catch (e: NoSuchElementException) {
        val e = 0
        e
    }
    fun limit(limit: Int): Int {
        val sum = limit
        return sum
    }
    return sum + limit(y)
}
