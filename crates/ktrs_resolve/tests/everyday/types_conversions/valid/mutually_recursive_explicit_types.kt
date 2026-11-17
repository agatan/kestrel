// Looks like mutually recursive functions with inferred types, but one return type is declared.
fun isEven(n: Int): Boolean = if (n == 0) true else isOdd(n - 1)

fun isOdd(n: Int) = if (n == 0) false else isEven(n - 1)

fun countdown(n: Int): List<Int> {
    fun step(i: Int): List<Int> = if (i < 0) emptyList() else listOf(i) + step(i - 1)
    return step(n)
}

fun main() {
    println(isEven(10))
    println(countdown(3))
}
