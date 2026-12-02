// A plain type parameter is passed on to a function that needs a reified one.
package events

inline fun <reified T> typeName(): String = T::class.java.simpleName

fun <T> describe(value: T): String = typeName<T>() + ": " + value
