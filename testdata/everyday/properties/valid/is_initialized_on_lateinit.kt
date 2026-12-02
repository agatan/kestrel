// Looks like an `isInitialized` check on an ordinary property, but `config` is `lateinit`.
class Server {
    lateinit var config: String

    fun start() {
        if (!::config.isInitialized) {
            config = "fallback"
        }
        println(config)
    }
}

fun main() {
    Server().start()
}
