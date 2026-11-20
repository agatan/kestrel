// Mistake: an annotation that only exists for other platforms (kotlin.js.JsName) is used in JVM code.
package shop.export

import kotlin.js.JsName

class PriceFormatter {
    @JsName("formatPrice")
    fun format(cents: Long): String = "${cents / 100}.${cents % 100}"
}

fun main() {
    println(PriceFormatter().format(1250))
}
