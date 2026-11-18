// Looks like lambdas with undetermined parameters in branches, but an expected type or a declared type fixes each parameter.
fun formatter(compact: Boolean): (Int) -> String = if (compact) {
    { value -> value.toString() }
} else {
    { value -> "[" + value + "]" }
}

fun parser(strict: Boolean) = try {
    { text: String -> text.length }
} catch (e: IllegalStateException) {
    null
}

fun pick(first: Boolean) = if (first) { { 1 } } else { { 2 } }

val lengths: List<(String) -> Int> = listOf({ it.length }, if (true) { { s -> s.length } } else { { s -> 0 } })
