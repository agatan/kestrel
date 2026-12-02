// A projection written in the type arguments of a call: projections belong to types, a call needs concrete arguments.
class Box<T>(val items: MutableList<T> = mutableListOf())

fun <T> emptyBox(): Box<T> = Box()

fun build(): Int {
    val any = Box<*>()
    val readOnly = Box<out Number>()
    val sink = emptyBox<in Int>()
    return any.items.size + readOnly.items.size + sink.items.size
}
