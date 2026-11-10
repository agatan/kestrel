// @JvmStatic is only meaningful in objects and companion objects.
package factories

class Parser {
    @JvmStatic
    fun default(): Parser = Parser()
}
