// The function was moved out of its class and still uses `this`.
package accounts

class Account(val owner: String, val balance: Long)

fun describe(): String = "${this.owner}: ${this.balance}"
