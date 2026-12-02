// Valid look-alike: self-referential bounds without projections and a supertype that mentions the class with the same argument.
interface Shape<T : Shape<T>>

interface Sortable<T : Comparable<T>>

class Tree<T : Tree<T>>(val children: List<T>)

interface Holder<W>

interface Stable<X> : Holder<Stable<X>>

abstract class Builder<S : Builder<S>> {
    abstract fun self(): S

    fun named(name: String): S = self()
}
