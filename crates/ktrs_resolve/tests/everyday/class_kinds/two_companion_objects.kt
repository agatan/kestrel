// A class has at most one companion object.
package factories

class Parser {
    companion object {
        fun default(): Parser = Parser()
    }

    companion object Limits {
        const val MAX_DEPTH = 32
    }
}
