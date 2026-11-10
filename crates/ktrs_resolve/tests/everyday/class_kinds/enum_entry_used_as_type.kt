// An enum entry is a value, not a type.
package states

enum class State { OPEN, CLOSED }

fun reopen(state: State.CLOSED): State = State.OPEN
