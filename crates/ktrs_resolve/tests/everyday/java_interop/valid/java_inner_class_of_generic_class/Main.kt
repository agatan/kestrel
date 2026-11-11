// Valid: constructors of inner classes of a generic Java class, called on an instance and from a Kotlin subclass.
package app

import legacy.Cache

class NameCache : Cache<String>() {
    inner class Pinned(name: String) : Slot(name)

    fun pin(name: String): Int = Slot(name).key.length + Pinned(name).key.length + Versioned(name, 1).version
}

fun keys(cache: Cache<String>): Int {
    val reserved: Cache<String>.Slot = cache.reserve("a")
    val created = cache.Slot("b")
    val versioned = cache.Versioned<Long>("c", 2L)
    return reserved.key.length + created.key.length + versioned.version.toInt()
}
