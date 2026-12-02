// The check is on `first`, the use on `second`.
package names

fun initials(first: String?, second: String?): String {
    if (first != null) {
        return first.take(1) + second.take(1)
    }
    return ""
}
