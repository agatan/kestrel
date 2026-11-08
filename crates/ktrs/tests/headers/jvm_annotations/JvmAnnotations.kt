@file:JvmName("PublicApi")
package headers.jvmannotations

class JvmApi @JvmOverloads constructor(val value: Int = 1, val text: String = "x") {
    @JvmField val exposed: String = "field"
    @JvmName("renamed") fun original(): String = text
    @JvmOverloads fun overload(value: Int, text: String = "x", flag: Boolean = true): String = text
    companion object {
        @JvmStatic fun staticMethod(value: Int): Int = value
        @JvmField val field: Int = 42
        const val CONSTANT: String = "constant"
    }
}
@JvmName("renamedTop") fun originalTop(value: String): String = value
@JvmOverloads fun topOverload(value: Int = 42): Int = value
