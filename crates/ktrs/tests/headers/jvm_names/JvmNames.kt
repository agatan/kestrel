package headers.jvmnames

class Config @JvmOverloads constructor(val host: String, val port: Int = 80, val secure: Boolean = false) {
    @get:JvmName("isEnabled") val enabled: Boolean = true
    @set:JvmName("changeName") var name: String = "n"
    @JvmName("fetch") fun get(key: String): String? = null
    @JvmOverloads fun connect(timeout: Long = 1000, retries: Int = 3): Boolean = true
    @JvmSynthetic fun hidden(): Int = 0
    @Throws(IllegalStateException::class, java.io.IOException::class) fun risky() {}
    companion object {
        @JvmStatic fun create(host: String): Config = Config(host)
        @JvmStatic val shared: Config = Config("shared")
        @JvmStatic var mutableShared: Int = 0
        @JvmField var counter: Int = 0
    }
}
object Tools {
    @JvmStatic fun util(value: Int): Int = value
    @JvmField val field: String = "f"
    @JvmStatic @JvmOverloads fun join(a: String, b: String = "b"): String = a + b
    fun notStatic(): Int = 1
}
@JvmName("topRenamed") fun topLevel(value: Int): Int = value
@get:JvmName("readTop") val topProperty: Int = 3
@JvmOverloads fun topOverloads(a: Int, b: Int = 2, c: String = "c"): String = c
