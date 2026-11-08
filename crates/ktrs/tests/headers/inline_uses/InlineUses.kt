package headers.inlineuses

import kotlin.time.Duration

@JvmInline value class Meters(val value: Double)
@JvmInline value class Name(val raw: String)
@JvmInline value class Wrapper<T>(val item: T)
@JvmInline value class Nested(val name: Name)

fun length(m: Meters): Double = m.value
fun create(d: Double): Meters = Meters(d)
fun rename(n: Name?, other: Name): Name? = n
fun result(): Result<Int> = Result.success(1)
fun takesResult(r: Result<String>): Int = 1
fun unsigned(x: UInt, y: ULong?): UByte = 1u
fun timeout(d: Duration, label: String = "x"): String = label
fun wrap(w: Wrapper<String>, n: Nested): Wrapper<Int>? = null
fun generic(values: List<Meters>, map: Map<Name, Meters?>): Array<Meters> = emptyArray()
fun Meters.scaled(factor: Int): Meters = this
val Name.size: Int get() = raw.length
val defaultName: Name = Name("x")
suspend fun later(m: Meters): Meters = m

class Holder(val meters: Meters, var name: Name, val plain: Int) {
    constructor(text: String) : this(Meters(0.0), Name(text), 0)
    fun use(m: Meters, k: Int): Int = k
    fun ret(): Meters = meters
    fun nullable(m: Meters?): Meters? = m
    val half: Meters get() = meters
    var maybe: Name? = null
    fun <T> gen(t: T, m: Meters): T = t
    suspend fun sus(n: Name): Name = n
    fun defaults(m: Meters = Meters(1.0), n: Int = 2): Int = n
}
interface Measure { fun measure(m: Meters): Meters }
class Ruler : Measure { override fun measure(m: Meters): Meters = m }
data class Box(val m: Meters, val n: Name?)
