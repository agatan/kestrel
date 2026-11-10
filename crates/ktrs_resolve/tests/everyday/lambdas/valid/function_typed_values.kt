// Valid: function types as properties, parameters and results; returning lambdas.
package suppliers

class Config(private val properties: Map<String, String>) {
    val retries: () -> Int = { properties["retries"]?.toInt() ?: 3 }
    var onChange: ((String, String) -> Unit)? = null
    val validators: List<(String) -> Boolean> = listOf(String::isNotBlank, String::isNotEmpty)
}

fun counter(): () -> Int {
    var count = 0
    return { count += 1; count }
}

fun compose(f: (Int) -> Int, g: (Int) -> Int): (Int) -> Int = { g(f(it)) }

fun adder(n: Int) = fun(x: Int): Int = x + n

val twice = compose({ it + 1 }) { it * 2 }
val five = adder(2)(3) + counter()() + twice(0)
val factorial: (Int) -> Int = { n -> if (n <= 1) 1 else n * selfFactorial(n - 1) }

fun selfFactorial(n: Int): Int = factorial(n)
