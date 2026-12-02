// Valid: the same uses with the opt-in.
@RequiresOptIn
@Retention(AnnotationRetention.BINARY)
annotation class ExperimentalCache

@ExperimentalCache
class CacheEntry(val key: String)

@OptIn(ExperimentalCache::class)
typealias Entry = CacheEntry

@OptIn(ExperimentalCache::class)
fun describe(entry: Entry): String = entry.toString()

@OptIn(ExperimentalCache::class)
fun newEntry(key: String): CacheEntry = CacheEntry(key)

@OptIn(ExperimentalCache::class)
fun entries(): List<Any> = listOf(newEntry("a"), newEntry("b"))
