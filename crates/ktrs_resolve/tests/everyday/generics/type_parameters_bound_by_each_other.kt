// Type parameters whose upper bounds lead back to themselves.
package everyday.generics

class Graph<N : E, E : N>(val nodes: List<N>, val edges: List<E>)

interface Sorter<T : T?>

fun <A : B, B : C, C : A> rotate(a: A, b: B, c: C): Triple<B, C, A> = Triple(b, c, a)

val <K : K> List<K>.firstKey: K get() = first()
