// Valid: contracts on a destructuring `component1` and on a `holdsIn` condition that checks an explicit type argument.
@file:OptIn(kotlin.contracts.ExperimentalContracts::class, kotlin.contracts.ExperimentalExtendedContracts::class)

package shop.parcels

import kotlin.contracts.contract

class Parcel<T>(val content: T, val weight: Int)

operator fun <T> Parcel<T>?.component1(): T? {
    contract { (this@component1 != null) implies returnsNotNull() }
    return this?.content
}

operator fun <T> Parcel<T>?.component2(): Int = this?.weight ?: 0

inline fun <reified T> whenIs(value: Any, block: () -> Unit) {
    contract { (value is T) holdsIn block }
    if (value is T) block()
}

fun describe(parcel: Parcel<String>, extra: Any) {
    val (content, weight) = parcel
    println(content.length + weight)
    whenIs<String>(extra) { println(extra.length) }
}

fun main() {
    describe(Parcel("books", 3), "fragile")
}
