// Valid: a Java method whose last parameter is a `Continuation` is called as a suspend function without it.
package app

class CachedLoader : Loader {
    override suspend fun <T : Any> load(key: T): T = key
    override suspend fun name(): String = "cache"
    override fun size(): Int = 0
}

suspend fun <T : Any> loadAll(loader: Loader, keys: List<T>): List<Any?> {
    val label: String = loader.name()
    println(label + loader.size())
    return keys.map { loader.load(it) }
}
