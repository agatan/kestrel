// Looks like projections in call type arguments, but they are nested in a type argument or belong to a type, not to the call.
class Box<T>(val items: MutableList<T> = mutableListOf())

class Registry<T> {
    val entries = mutableListOf<T>()
}

typealias BoxOf<T> = Box<T>
typealias Boxes = Registry<Box<*>>

fun <T> emptyBox(): Box<T> = Box()

fun build(source: Box<out Number>): Int {
    val nested = Box<Box<*>>()
    val viaAlias = BoxOf<List<out Number>>()
    val boxes = Boxes()
    val readOnly: Box<out Number> = emptyBox<Int>()
    val any: Box<*> = source
    val kind = Box::class
    return nested.items.size + viaAlias.items.size + boxes.entries.size + readOnly.items.size + any.items.size + kind.hashCode()
}
