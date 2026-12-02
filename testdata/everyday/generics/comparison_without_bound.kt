// `T` has no Comparable bound, so `>` is not available.
package math

fun <T> largest(first: T, second: T): T = if (first > second) first else second
