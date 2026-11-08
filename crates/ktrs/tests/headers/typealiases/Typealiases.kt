package headers.typealiases

typealias Name = String
typealias Names = List<Name>
typealias Handler<T> = (T) -> Unit
typealias StringMap<V> = Map<String, V>
typealias Matrix = Array<IntArray>
internal typealias Hidden = Int
class Box<T>(val value: T)
typealias IntBox = Box<Int>
fun greet(name: Name, others: Names): Name = name
fun handle(handler: Handler<Int>, map: StringMap<Names>): IntBox = Box(1)
val matrix: Matrix = arrayOf()
class UsesAlias(val handler: Handler<String>) {
    fun lookup(map: StringMap<Int>): Name? = null
}
