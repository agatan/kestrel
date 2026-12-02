// Valid: a property with a private setter is readable everywhere and settable inside.
package accounts

class Account {
    var balance: Long = 0
        private set

    var owner: String = ""
        internal set

    fun deposit(amount: Long) {
        balance += amount
    }
}

fun describe(account: Account): String {
    account.owner = "ada"
    account.deposit(10)
    return "${account.owner}: ${account.balance}"
}
