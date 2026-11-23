// A value class without @JvmInline, written after a visibility modifier and an annotation.
package everyday.classkinds

annotation class Tagged

@Tagged
internal value class OrderNumber(val raw: Long)

internal fun describe(number: OrderNumber): String = "order ${number.raw}"
