// A value of type `A` is returned as `B`.
package converting

fun <A, B> convert(value: A, fallback: B): B {
    if (value != null) return value
    return fallback
}
