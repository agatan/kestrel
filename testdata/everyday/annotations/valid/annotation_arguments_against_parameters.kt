// Annotation arguments of every common shape, each matching its parameter's type.
package valid.annotation.arguments

import kotlin.reflect.KClass

enum class Level { LOW, HIGH }

annotation class Limits(val min: Long, val max: Byte = 10, val ratio: Double = 1.0, val scale: Float = 2f)
annotation class Tags(vararg val names: String)
annotation class Codes(val values: IntArray, val unsigned: UIntArray = [], val bytes: ByteArray = [1, 2])
@Target(AnnotationTarget.FUNCTION, AnnotationTarget.VALUE_PARAMETER, AnnotationTarget.TYPE)
annotation class Owner(val name: String, val level: Level = Level.LOW)
annotation class Nested(val owner: Owner, val owners: Array<Owner> = [])
annotation class Types(val main: KClass<*>, vararg val others: KClass<out Number>)
annotation class Flags(val enabled: Boolean, val mark: Char = 'x', val text: String = "a" + "b")

const val PREFIX = "api"
const val LIMIT = 100

@OptIn(ExperimentalUnsignedTypes::class)
class Service {
    @Limits(1, 20)
    fun a() {}

    @Limits(min = LIMIT.toLong(), ratio = 0.5, scale = 1.5f)
    fun b() {}

    @Tags
    fun c() {}

    @Tags("x", "y", PREFIX)
    fun d() {}

    @Tags(names = ["x", "y"])
    fun e() {}

    @Tags(*["x", "y"])
    fun f() {}

    @Codes([1, 2, 3], [1u, 2u])
    fun g() {}

    @Codes(values = intArrayOf(LIMIT, -1), bytes = [])
    fun h() {}

    @Nested(Owner("me"), [Owner("you", Level.HIGH)])
    fun i() {}

    @Nested(owner = Owner(name = "$PREFIX-team"))
    fun j() {}

    @Types(String::class, Int::class, Long::class)
    fun k() {}

    @Flags(true, 'y', PREFIX + LIMIT)
    fun l() {}

    @Flags(enabled = LIMIT > 10)
    fun m() {}

    fun local() {
        @Limits(min = 5L)
        val x = 1
        @Tags("local")
        fun inner() {}
        inner()
        println(x)
    }
}

@Owner("file")
fun top(@Owner("param") p: Int): @Owner("type") Int = p
