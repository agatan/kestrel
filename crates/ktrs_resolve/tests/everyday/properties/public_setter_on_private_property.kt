// A setter that is more visible than its property.
package session

class Session {
    private var token: String = ""
        public set

    fun isOpen(): Boolean = token.isNotEmpty()
}
