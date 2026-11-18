// Type parameters of properties used through receivers and bounds; anonymous functions without defaults; an interface declaring methods of Any abstractly.
package everyday.generics

val <T> List<T>.second: T get() = this[1]

val <K, V : Comparable<K>> Map<K, List<V>>.firstValues: List<V> get() = values.first()

val <E : Enum<E>> E.label: String get() = name.lowercase()

val <A, B : List<A>> B.head: A get() = first()

interface Entity {
    val id: Int

    override fun toString(): String

    override fun equals(other: Any?): Boolean

    fun equals(other: Entity): Boolean = other.id == id

    fun hashCode(seed: Int): Int = seed + id
}

data object Root {
    override fun toString(): String = "root"
}

enum class Level(val weight: Int) {
    LOW(1);

    constructor() : this(0)
}

val pad = fun(text: String, width: Int): String = text.padEnd(width)

val load: suspend () -> Int = { 1 }
