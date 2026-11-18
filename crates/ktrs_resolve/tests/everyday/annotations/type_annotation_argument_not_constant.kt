// The limit of a type-use annotation is computed by a function call instead of a constant.
package everyday.annotations

@Target(AnnotationTarget.TYPE)
annotation class MaxLength(val value: Int)

fun defaultLimit(): Int = 80

class Title(val text: @MaxLength(defaultLimit()) String)

fun shorten(text: @MaxLength(defaultLimit()) String): List<@MaxLength(defaultLimit() / 2) String> = text.chunked(40)
