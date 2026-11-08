package headers.entrybodies

interface Describable { fun describe(): String }
enum class Level(val weight: Int) : Describable {
    LOW(1) {
        override val symbol: String get() = "l"
        override fun describe(): String = "low"
    },
    HIGH(10) {
        override val symbol: String = "h"
        override fun describe(): String = "high"
        override fun scaled(factor: Int): Int = weight * factor
    },
    NONE(0) {
        override val symbol: String get() = ""
        override fun describe(): String = ""
    };
    abstract val symbol: String
    open fun scaled(factor: Int): Int = factor
}
open class Loader {
    open suspend fun load(key: String): ByteArray? = null
    suspend fun fixed(): Int = 1
    protected open suspend fun <T> retry(block: suspend () -> T): T = block()
}
abstract class AbstractLoader : Loader() {
    abstract suspend fun abstractLoad(): Int
    override suspend fun load(key: String): ByteArray? = null
}
