// Diamonds over a generic interface whose type arguments agree, also through aliases and outer parameters.
package everyday.generics

interface Source<out T> {
    fun next(): T
}

interface Named<T> : Source<T>

interface Counted<T> : Source<T>

typealias Text = String

abstract class Labels : Named<String>, Counted<Text>, Comparable<Labels>

abstract class Wrapper<E> : Named<List<E>>, Counted<List<E>>, Source<List<E>> {
    abstract inner class Inner : Named<E>, Counted<E>
}

enum class Level : Comparable<Level>, Source<Level> {
    LOW;

    override fun next(): Level = LOW
}

fun <T> pick(value: T): T where T : Named<String>, T : Counted<String> = value

val anonymous: Source<Int> = object : Named<Int>, Counted<Int> {
    override fun next(): Int = 1
}

class Cache<K, V> : java.util.LinkedHashMap<K, V>(), MutableMap<K, V>

class Names : java.util.ArrayList<String>(), List<String>, RandomAccess
