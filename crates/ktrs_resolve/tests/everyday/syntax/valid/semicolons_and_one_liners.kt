// Valid: optional semicolons, several statements on one line, an empty class body.
package misc

class Marker {}

enum class Level { LOW, HIGH; }

fun swap(pair: Pair<Int, Int>): Pair<Int, Int> { val (a, b) = pair; return b to a }

fun noop() {};
