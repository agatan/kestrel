// A named object cannot be declared inside a function.
package counters

fun nextId(): Int {
    object Counter {
        var value = 0
    }
    return ++Counter.value
}
