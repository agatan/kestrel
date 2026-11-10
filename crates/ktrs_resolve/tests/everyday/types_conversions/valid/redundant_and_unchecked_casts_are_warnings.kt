// Valid: redundant casts, casts that cannot succeed, unchecked casts and trivial `is` checks are only warnings.
package casting

fun casts(value: Any, list: List<String>): Int {
    val text = value as String
    val same = text as String
    val items = value as List<Int>
    val check = text is String
    val useless = list as List<String>
    return same.length + items.size + (if (check) 1 else 0) + useless.size
}

fun <T> generic(value: T, other: Any?): T {
    val cast = other as T
    return cast ?: value
}
