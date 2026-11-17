// Two functions with expression bodies call each other, and neither declares its return type.
fun isEven(n: Int) = if (n == 0) true else isOdd(n - 1)

fun isOdd(n: Int) = if (n == 0) false else isEven(n - 1)

fun main() {
    println(isEven(10))
}
