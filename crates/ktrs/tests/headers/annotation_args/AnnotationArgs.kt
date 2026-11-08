package headers.annotationargs

import kotlin.reflect.KClass

enum class Level { LOW, HIGH }
@Retention(AnnotationRetention.RUNTIME)
annotation class Info(val author: String, val version: Int = 1, val level: Level = Level.LOW)
@Retention(AnnotationRetention.RUNTIME)
annotation class Tags(vararg val values: String)
@Retention(AnnotationRetention.RUNTIME)
annotation class Types(val types: Array<KClass<*>>, val primary: KClass<out Number> = Int::class)
@Retention(AnnotationRetention.RUNTIME)
annotation class Nested(val info: Info, val infos: Array<Info> = [])
@Retention(AnnotationRetention.BINARY)
annotation class Numbers(val longs: LongArray, val chars: CharArray = ['a'], val d: Double = 0.5, val f: Float = 1f, val b: Byte = 1, val s: Short = 2, val z: Boolean = false)
@Retention(AnnotationRetention.SOURCE)
annotation class SourceOnly
@Target(AnnotationTarget.TYPE)
annotation class TypeMark

@Info("class", 2, Level.HIGH)
@Tags("a", "b")
@Types([String::class, Int::class, Array<String>::class])
@Nested(Info("nested"), [Info("x"), Info("y", level = Level.HIGH)])
@Numbers([1L, 2L], d = 1.25)
@SourceOnly
class Annotated(@param:Info("ctor") val first: String, @property:Tags("prop") val second: Int) {
    @Info("function") @SourceOnly
    fun call(@Tags("p") value: String, other: @TypeMark Int): String = value
    @setparam:Tags("setparam") @set:Info("setter") var mutable: String = ""
    @Deprecated("old", ReplaceWith("call(x, 1)"), DeprecationLevel.WARNING)
    fun old(x: String): String = x
}
@Info("top") fun top(): Int = 1
fun String.receiver(@Tags("r") value: Int): Int = value
@Suppress("unused") val suppressed: Int = 1
