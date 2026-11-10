// A private top-level function of another file of the same package is used.
package security

fun check(password: String, expected: Int): Boolean = (password + salt()).hashCode() == expected
