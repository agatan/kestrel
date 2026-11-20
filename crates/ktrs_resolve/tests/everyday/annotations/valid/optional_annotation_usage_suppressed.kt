// Valid: code shared with other platforms keeps a platform-only annotation and suppresses the error about it.
@file:Suppress("OPTIONAL_DECLARATION_USAGE_IN_NON_COMMON_SOURCE")

package shop.export

import kotlin.js.JsName
import kotlin.native.concurrent.ThreadLocal

class LabelPrinter {
    @JsName("printLabel")
    fun print(label: String): String = "[$label]"
}

@ThreadLocal
private val defaultLabels: List<String> = listOf("fragile", "heavy")

fun main() {
    val printer = LabelPrinter()
    defaultLabels.forEach { println(printer.print(it)) }
}
