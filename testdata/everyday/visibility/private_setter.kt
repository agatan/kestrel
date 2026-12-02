// The property can only be set inside its class.
package accounts

class Account {
    var balance: Long = 0
        private set

    fun deposit(amount: Long) {
        balance += amount
    }
}

fun reset(account: Account) {
    account.balance = 0
}
