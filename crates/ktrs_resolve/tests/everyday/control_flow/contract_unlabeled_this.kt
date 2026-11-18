// Inside the contract block `this` is the contract builder, not the receiver of the function.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class)

package everyday.controlflow

import kotlin.contracts.contract

class Session(val user: String)

fun Session?.isActive(): Boolean {
    contract {
        returns(true) implies (this != null)
    }
    return this != null
}

fun greet(session: Session?): String = if (session.isActive()) "hello ${session.user}" else "nobody"
