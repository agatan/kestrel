// An opt-in class used through a type alias, or as the inferred type argument of a call,
// needs the opt-in too.
@RequiresOptIn
@Retention(AnnotationRetention.BINARY)
annotation class ExperimentalCache

@ExperimentalCache
class CacheEntry(val key: String)

typealias Entry = CacheEntry

fun describe(entry: Entry): String = entry.toString()

@OptIn(ExperimentalCache::class)
fun newEntry(key: String): CacheEntry = CacheEntry(key)

fun entries() = listOf(newEntry("a"), newEntry("b"))
