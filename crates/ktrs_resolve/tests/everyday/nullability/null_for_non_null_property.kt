// A non-null property is reset with null.
package session

class Session {
    var token: String = ""

    fun logout() {
        token = null
    }
}
