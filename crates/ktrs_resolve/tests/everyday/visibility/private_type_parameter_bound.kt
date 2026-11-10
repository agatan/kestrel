// A public generic function is bounded by a private interface.
package sorting

private interface Ranked {
    val rank: Int
}

fun <T : Ranked> best(items: List<T>): T? = items.maxByOrNull { it.rank }
