// A value class cannot store anything besides its wrapped value.
package emails

@JvmInline
value class Email(val address: String) {
    val domain: String = address.substringAfter('@')
}
