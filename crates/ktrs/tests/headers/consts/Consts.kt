package headers.consts

const val INT: Int = -7
const val LONG: Long = 1L shl 40
const val BYTE: Byte = 12
const val SHORT: Short = -300
const val CHAR: Char = 'x'
const val BOOL: Boolean = true
const val FLOAT: Float = 1.5f
const val DOUBLE: Double = 2.25
const val STRING: String = "a\tbé😀"
const val EXPR: Int = INT * 3 + 1
const val CONCAT: String = STRING + "!" + INT
private const val PRIVATE: Int = 1
internal const val INTERNAL: String = "internal"
object Limits {
    const val MAX: Int = Int.MAX_VALUE
    const val MIN_LONG: Long = Long.MIN_VALUE
    val notConst: Int = 5
}
class WithConst {
    companion object {
        const val TAG: String = "WithConst"
    }
}
val inferredString = "inferred"
val inferredInt = 40 + 2
