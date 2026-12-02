// A lambda parameter of an inline function cannot be stored unless it is `noinline`.
package callbacks

class Callbacks {
    val pending = mutableListOf<() -> Unit>()

    inline fun defer(action: () -> Unit) {
        pending.add(action)
    }
}
