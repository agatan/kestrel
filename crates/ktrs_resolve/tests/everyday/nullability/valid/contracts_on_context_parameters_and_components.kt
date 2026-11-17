// Contracts kotlinc applies that look like they should not: on a context parameter passed
// implicitly, on a reified-free type check (AllowCheckForErasedTypesInContracts), and on the
// `component1` call of a destructuring declaration.
@file:OptIn(ExperimentalContracts::class)

import kotlin.contracts.ExperimentalContracts
import kotlin.contracts.contract
import kotlin.reflect.KClass

context(user: String?)
fun requireUser() {
    contract { returns() implies (user != null) }
    requireNotNull(user)
}

context(user: String?)
fun greeting(): String {
    requireUser()
    return "hello " + user.uppercase()
}

fun <T : Any> isOf(type: KClass<T>, value: Any?): Boolean {
    contract { returns(true) implies (value is T) }
    return type.isInstance(value)
}

fun lengthIfString(value: Any?): Int = if (isOf(String::class, value)) value.length else -1

class Row(val cells: List<String>)

operator fun Row?.component1(): String {
    contract { returns() implies (this@component1 != null) }
    return checkNotNull(this).cells[0]
}

operator fun Row?.component2(): String = checkNotNull(this).cells[1]

fun firstCells(row: Row?): Int {
    val (first, second) = row
    return row.cells.size + first.length + second.length
}

fun main() {
    with("ann" as String?) { println(greeting()) }
    println(lengthIfString("abc"))
    println(firstCells(Row(listOf("a", "b"))))
}
