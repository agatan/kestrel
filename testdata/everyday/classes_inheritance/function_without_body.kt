// The body was removed and the function not made abstract.
package validators

class EmailValidator {
    fun isValid(email: String): Boolean

    fun normalize(email: String): String = email.trim().lowercase()
}
