// A value class wraps exactly one value.
package money

@JvmInline
value class Money(val amount: Long, val currency: String)
