// Both components of a pair are given the same name, in a declaration and in a lambda parameter.
fun describe(ranges: Map<String, Pair<Int, Int>>): List<String> {
    val (low, low) = ranges.getValue("default")
    return ranges.values.map { (bound, bound) -> "$low..$bound" }
}
