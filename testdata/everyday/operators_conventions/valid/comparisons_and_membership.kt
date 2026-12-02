// Valid: comparison operators on Comparable types, `in` on ranges, collections, strings and maps.
package versions

data class Version(val major: Int, val minor: Int) : Comparable<Version> {
    override fun compareTo(other: Version): Int = compareValuesBy(this, other, Version::major, Version::minor)
}

fun demo(a: Version, b: Version, names: Set<String>, limits: Map<String, Int>): Boolean {
    val range = a..b
    return a < b && a <= b && maxOf(a, b) == b && a in range &&
        "x" in names && "limit" !in limits && 'a' in "abc" && "ab" in "abc" &&
        3 in 1..10 && 2.5 in 1.0..3.0 && "b" > "a" && 'b' >= 'a' && 1 < 2L && 1.5 > 1
}
