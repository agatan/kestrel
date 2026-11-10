// A lambda cannot refer to the variable it initializes.
package math

val factorial = { n: Int -> if (n <= 1) 1 else n * factorial(n - 1) }
