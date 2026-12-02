// Contracts with every supported effect, labeled receivers and a user function named `contract`.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class)

package everyday.controlflow

import kotlin.contracts.InvocationKind
import kotlin.contracts.contract

open class Session(val user: String) {
    fun isAdmin(): Boolean {
        contract {
            returns(true) implies (this@Session is AdminSession)
        }
        return this is AdminSession
    }
}

class AdminSession : Session("root")

fun Session?.isActive(): Boolean {
    contract {
        returns(true) implies (this@isActive != null)
        returns(false) implies (this@isActive == null)
    }
    return this != null
}

fun check(value: Any?, flag: Boolean): Boolean {
    contract {
        returns(true) implies (value is String && flag || value !is Int && !flag)
        returnsNotNull() implies (value != null)
    }
    return value is String && flag || value !is Int && !flag
}

inline fun <reified T> typed(value: Any?): Boolean {
    contract {
        returns(true) implies (value is T)
    }
    return value is T
}

inline fun <T> once(first: () -> T, second: () -> Unit): T {
    contract {
        callsInPlace(first, InvocationKind.EXACTLY_ONCE)
        callsInPlace(second)
    }
    second()
    return first()
}

class Recipe {
    fun contract(steps: () -> Unit): Int {
        steps()
        return 1
    }

    open fun cook(): Int {
        contract { }
        return contract { println("stir") }
    }
}

fun greet(session: Session?, value: Any?): String {
    val name: String
    once({ name = "x" }) {}
    if (session.isActive() && check(value, true) && typed<String>(value)) {
        return session.user + value.length + name
    }
    return "nobody"
}
