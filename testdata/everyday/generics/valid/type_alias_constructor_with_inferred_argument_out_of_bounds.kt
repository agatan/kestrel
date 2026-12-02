// Valid, with a warning: the type argument inferred for the alias's parameter violates the bound
// of the class it is passed to in the expansion.
class Tagged<T : CharSequence>
class Entry<V, Tag>(val value: V)

typealias TaggedEntry<V> = Entry<V, Tagged<V>>

val text = TaggedEntry("ok")
val number = TaggedEntry(42)
