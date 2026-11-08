package headers.defaults

class Builder(val name: String = "builder", val size: Int = 10, val tags: Set<String> = emptySet()) {
    fun build(prefix: String = name, count: Int = size * 2, flag: Boolean = false): String = prefix
    fun <T> pick(value: T, fallback: T = value): T = fallback
    open class Inner(val a: Int = 1)
}
fun withDefaults(a: Int, b: String = "b", c: Long = 3L, d: Double = 1.0, e: Char = 'e'): String = b
fun String.extDefault(times: Int = 2): String = repeat(times)
fun many(
    p0: Int = 0, p1: Int = 1, p2: Int = 2, p3: Int = 3, p4: Int = 4, p5: Int = 5, p6: Int = 6, p7: Int = 7,
    p8: Int = 8, p9: Int = 9, p10: Int = 10, p11: Int = 11, p12: Int = 12, p13: Int = 13, p14: Int = 14, p15: Int = 15,
    p16: Int = 16, p17: Int = 17, p18: Int = 18, p19: Int = 19, p20: Int = 20, p21: Int = 21, p22: Int = 22, p23: Int = 23,
    p24: Int = 24, p25: Int = 25, p26: Int = 26, p27: Int = 27, p28: Int = 28, p29: Int = 29, p30: Int = 30, p31: Int = 31,
    p32: Int = 32,
): Int = p32
interface WithDefaultMethod { fun call(value: Int = 5): Int = value }
