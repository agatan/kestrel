// Use-site targets copied from a property onto declarations that have no such part.
package everyday.annotations

annotation class Audited

class Account(val owner: String) {
    @get:Audited
    fun balance(): Int = 0

    @set:Audited
    val limit: Int = 100

    @delegate:Audited
    val currency: String = "EUR"

    @field:Audited
    val label: String by lazy { owner }
}

@file:Audited
fun describe(account: Account): String = account.owner
