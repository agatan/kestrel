// The error class does not extend Exception.
package domain

class InsufficientFunds(val missing: Long)

fun withdraw(balance: Long, amount: Long): Long {
    if (amount > balance) throw InsufficientFunds(amount - balance)
    return balance - amount
}
