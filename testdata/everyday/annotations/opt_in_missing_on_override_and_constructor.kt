// Mistake: experimental API is overridden, constructed through a supertype call, an enum entry and a companion without opting in.
import Registry.register

@RequiresOptIn
annotation class ExperimentalStorage

interface Storage {
    @ExperimentalStorage
    fun compact()
}

class FileStorage : Storage {
    override fun compact() {}
}

open class Cache @ExperimentalStorage constructor(val size: Int)

class SmallCache : Cache(16)

enum class Tier @ExperimentalStorage constructor(val weight: Int) {
    HOT(2),
}

@ExperimentalStorage
object Registry {
    fun register(name: String) {}
}

class Settings {
    @ExperimentalStorage
    companion object {
        const val LIMIT = 10
    }
}

data class Entry(@property:ExperimentalStorage val key: String, val value: Int)

fun setUp(entry: Entry) {
    register("files")
    val settings = Settings
    val (key, value) = entry
}
