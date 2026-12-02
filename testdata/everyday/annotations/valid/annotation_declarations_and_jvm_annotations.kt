// Annotation classes with every allowed member type, repeatable annotations applied twice, and
// @JvmField/@JvmStatic where they are allowed.
package valid.annotation.declarations

import kotlin.reflect.KClass

enum class Mode { FAST, SAFE }

annotation class Inner(val value: String)

typealias Label = String

annotation class Everything(
    val b: Boolean,
    val c: Char,
    val i: Int,
    val u: UInt,
    val s: String,
    val label: Label,
    val k: KClass<*>,
    val ks: Array<KClass<*>>,
    val ints: IntArray,
    val strings: Array<String>,
    val mode: Mode,
    val modes: Array<Mode>,
    val inner: Inner,
    val inners: Array<Inner>,
    vararg val rest: String,
) {
    annotation class Nested(val x: Int)
}

annotation class Chain(val next: Inner)

@Repeatable
annotation class Tag(val name: String)

@Target(AnnotationTarget.EXPRESSION, AnnotationTarget.TYPE)
@Retention(AnnotationRetention.SOURCE)
annotation class Note

@Tag("a")
@Tag("b")
class Tagged {
    @JvmField
    val id: Int = 1

    @JvmField
    var name: String = "n"

    fun read(value: @Note String): String = @Note value

    companion object {
        @JvmField
        val DEFAULT = Tagged()

        @JvmStatic
        fun create(): Tagged = Tagged()

        @JvmStatic
        val size: Int get() = 1

        const val MAX = 10
    }
}

object Registry {
    @JvmStatic
    fun lookup(name: String): String = name

    @JvmField
    val names = mutableListOf<String>()

    @get:JvmStatic
    val count: Int get() = names.size
}

interface Plugin {
    companion object {
        @JvmField
        val ID = "plugin"

        @JvmStatic
        fun describe(): String = ID
    }
}

class Point(@JvmField val x: Int, @JvmField val y: Int)

@Tag("top")
@Tag("level")
fun top(@Tag("p") @Tag("q") p: Int) = p
