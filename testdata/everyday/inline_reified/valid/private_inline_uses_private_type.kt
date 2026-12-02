// Valid look-alike: the inline function is private like the class, or the class is internal like the function.
private class Cache {
    fun size(): Int = 0
}

internal class Stats {
    fun count(): Int = 0
}

private fun newCache(): Cache = Cache()

internal fun newStats(): Stats = Stats()

private inline fun <T> measured(block: () -> T): T {
    val cache: Cache? = null
    newCache().size()
    return block()
}

internal inline fun <T> counted(block: () -> T): T {
    val stats: Stats? = null
    newStats().count()
    return block()
}

fun run(): Int = measured { counted { 1 } }
