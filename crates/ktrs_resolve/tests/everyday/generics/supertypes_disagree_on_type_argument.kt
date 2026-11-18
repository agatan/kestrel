// Two supertypes pass different arguments for the same type parameter of a common interface.
package everyday.generics

interface Source<T> {
    fun next(): T
}

interface Numbers : Source<Int>

interface Names : Source<String>

abstract class Mixed : Numbers, Names

fun <T> merge(value: T): T where T : Numbers, T : Names = value
