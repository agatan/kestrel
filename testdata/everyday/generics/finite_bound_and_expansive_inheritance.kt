// Mistake: a recursive bound through a projection, and a supertype that grows with every step of inheritance.
interface Shape<T : Shape<in T>>

class Tree<T : Tree<*>>

interface Holder<W>

interface Growing<X> : Holder<Growing<List<X>>>
