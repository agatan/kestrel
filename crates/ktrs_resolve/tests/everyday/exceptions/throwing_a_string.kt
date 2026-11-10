// Only Throwables can be thrown; the message is thrown instead of an exception.
package validation

fun requirePositive(amount: Long): Long {
    if (amount <= 0) {
        throw "amount must be positive: $amount"
    }
    return amount
}
