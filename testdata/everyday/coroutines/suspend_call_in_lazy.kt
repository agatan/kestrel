// The initializer of `lazy` is an ordinary lambda.
package clients

class Api {
    suspend fun version(): String = "1.0"
}

class Client(private val api: Api) {
    val version: String by lazy { api.version() }
}
