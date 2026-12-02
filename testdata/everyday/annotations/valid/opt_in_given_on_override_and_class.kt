// Valid look-alike: the override, the class or the constructor opts in; a warning-level marker only warns.
@RequiresOptIn
annotation class ExperimentalStorage

@RequiresOptIn(level = RequiresOptIn.Level.WARNING)
annotation class UnstableStorage

interface Storage {
    @ExperimentalStorage
    fun compact()

    @UnstableStorage
    fun size(): Int
}

class FileStorage : Storage {
    @OptIn(ExperimentalStorage::class)
    override fun compact() {}

    override fun size(): Int = 0
}

@OptIn(ExperimentalStorage::class)
class MemoryStorage : Storage {
    override fun compact() {}

    @UnstableStorage
    override fun size(): Int = 0
}

open class Cache @ExperimentalStorage constructor(val size: Int)

class SmallCache @OptIn(ExperimentalStorage::class) constructor() : Cache(16)

@OptIn(ExperimentalStorage::class)
enum class Tier @ExperimentalStorage constructor(val weight: Int) {
    HOT(2),
    COLD(1),
}

class Settings {
    @UnstableStorage
    companion object {
        const val LIMIT = 10
    }
}

data class Entry(@property:ExperimentalStorage val key: String, val value: Int)

@OptIn(ExperimentalStorage::class)
fun setUp(entry: Entry): Int {
    val settings = Settings
    val (key, value) = entry
    return key.length + value + settings.hashCode()
}
