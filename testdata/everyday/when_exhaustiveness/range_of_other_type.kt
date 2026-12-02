// An Int range is tested against a String subject.
package buckets

fun bucket(age: String): String = when (age) {
    in 0..17 -> "minor"
    else -> "adult"
}
