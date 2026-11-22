// Valid: inside a builder lambda whose type is still inferred, a delegated local variable and a called function reference.
package shop.reports

import kotlin.reflect.KProperty

class Report<T> {
    fun newest(): T = TODO()
    fun add(item: T) {}
}

fun <T> report(fill: Report<T>.() -> Unit): Report<T> = Report<T>().apply(fill)

class Cached<V>(private val value: V) {
    operator fun getValue(thisRef: Nothing?, property: KProperty<*>): V = value
}

class Invoice(val total: Int)

fun defaultInvoice() = Invoice(0)

fun printTotal(invoice: Invoice) {
    println(invoice.total)
}

fun main() {
    val invoices = report {
        val latest by Cached(newest())
        printTotal(latest)
    }
    val defaults = report {
        add((::defaultInvoice)())
    }
    println(listOf(invoices, defaults).size)
}
