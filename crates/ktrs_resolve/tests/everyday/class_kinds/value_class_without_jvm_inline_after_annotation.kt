// Mistake: a value class without @JvmInline; other modifiers and an annotation come before the `value` keyword.
package shop.money

annotation class Audited

@Audited public value class Cents(val amount: Long)

fun main() {
    println(Cents(1250).amount)
}
