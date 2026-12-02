// A type alias that fixes a projection cannot be used to call the constructor: there is no concrete type argument.
class Registry<T> {
    val entries = mutableListOf<T>()
}

typealias AnyRegistry = Registry<*>
typealias NumberSource = Registry<out Number>

fun build(): Int {
    val any = AnyRegistry()
    val numbers = NumberSource()
    return any.entries.size + numbers.entries.size
}
