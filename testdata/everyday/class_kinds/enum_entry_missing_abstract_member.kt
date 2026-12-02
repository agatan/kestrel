// One entry does not implement the abstract function of the enum.
package operations

enum class Operation {
    ADD {
        override fun apply(a: Int, b: Int): Int = a + b
    },
    SUBTRACT;

    abstract fun apply(a: Int, b: Int): Int
}
