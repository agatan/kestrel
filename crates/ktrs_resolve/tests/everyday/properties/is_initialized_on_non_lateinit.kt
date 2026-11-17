// `config` stopped being `lateinit` in a refactoring, but the `isInitialized` check stayed.
class Server {
    var config: String = "default"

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
