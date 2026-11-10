// A property getter cannot suspend.
package sessions

class TokenStore {
    suspend fun current(): String = "token"
}

class Session(private val tokens: TokenStore) {
    val token: String
        get() = tokens.current()
}
