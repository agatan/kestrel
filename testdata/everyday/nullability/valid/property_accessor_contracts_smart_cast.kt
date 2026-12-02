// Contracts on property accessors (stable since 2.3): reading the getter or assigning through the
// setter smart casts the receiver and the assigned value like a function contract would.
@file:OptIn(ExperimentalContracts::class)

import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.contract

var String?.checked: String
    get() {
        contract { returns() implies (this@checked != null) }
        return this ?: throw IllegalStateException("missing")
    }
    set(value) {
        contract { returns() implies (this@checked != null) }
        requireNotNull(this)
        println(value)
    }

class Config {
    var port: Int?
        get() = 8080
        set(value) {
            contract { returns() implies (value != null) }
            requireNotNull(value)
        }
}

fun describe(name: String?): Int {
    name.checked
    return name.length
}

fun update(name: String?, config: Config, port: Int?) {
    name.checked = "x"
    println(name.length)
    config.port = port
    println(port + 1)
}

fun main() {
    println(describe("a"))
    update("b", Config(), 1)
}
