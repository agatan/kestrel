// Mistake: an internal inline function mentions a private class and calls a private function returning it.
private class Cache {
    fun size(): Int = 0
}

private fun newCache(): Cache = Cache()

internal inline fun <T> measured(block: () -> T): T {
    val cache: Cache? = null
    newCache()
    return block()
}
