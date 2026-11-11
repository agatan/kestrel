// A local class and an anonymous object extend a sealed class.
package states

sealed class State {
    object Idle : State()
}

fun probe(): State {
    class Temporary : State()
    return object : State() {}
}
