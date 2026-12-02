// `+=` on a var property of an out-projected receiver needs the setter, which the projection prohibits.
package everyday.generics

interface Slot<T> {
    var content: T
}

fun appendSuffix(slot: Slot<out String>) {
    slot.content += "!"
}
