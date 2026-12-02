// The class declares no `plus`.
package money

class Money(val cents: Long)

fun total(net: Money, tax: Money): Money = net + tax
