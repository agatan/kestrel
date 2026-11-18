// Bounds that mention the parameter itself inside a type argument, or another parameter once.
package everyday.generics

interface Node<Self : Node<Self>> {
    fun next(): Self?
}

class Ranked<T : Comparable<T>, U : T>(val low: T, val high: U) {
    inner class Window<V : U>(val value: V)
}

fun <A : Comparable<A>, B : A, C : B?> smallest(a: A, b: B, c: C): A = if (c != null && c < a) c else if (b < a) b else a

fun <E : Enum<E>> names(values: Array<E>): List<String> = values.map { it.name }

fun use(): Int {
    fun <X : Comparable<X>, Y : X> larger(x: X, y: Y): X = if (y > x) y else x
    return larger(1, 2) + smallest(3, 2, 1)
}
