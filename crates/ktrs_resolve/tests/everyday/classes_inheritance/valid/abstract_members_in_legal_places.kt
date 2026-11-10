// Valid: abstract members in abstract and sealed classes, interfaces and enums; bodies where allowed.
package members

interface Renderer {
    fun render(text: String): String
    fun name(): String = "renderer"
    val width: Int
    val wide: Boolean get() = width > 80
}

abstract class BaseRenderer : Renderer {
    abstract fun prefix(): String
    protected abstract val suffix: String
    override fun render(text: String): String = prefix() + text + suffix
    open fun reset() {}
}

sealed class Node {
    abstract fun children(): List<Node>
}

class Leaf : Node() {
    override fun children(): List<Node> = emptyList()
}

enum class Align {
    LEFT {
        override fun pad(text: String, width: Int): String = text.padEnd(width)
    },
    RIGHT {
        override fun pad(text: String, width: Int): String = text.padStart(width)
    };

    abstract fun pad(text: String, width: Int): String
}

external fun nativeChecksum(data: ByteArray): Int

class Plain(override val width: Int, override val suffix: String = "") : BaseRenderer() {
    override fun prefix(): String = Align.LEFT.pad("", 1)
}
