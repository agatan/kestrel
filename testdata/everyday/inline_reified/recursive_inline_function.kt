// An inline function cannot call itself.
package math

inline fun factorial(n: Int, onStep: (Int) -> Unit): Int {
    onStep(n)
    return if (n <= 1) 1 else n * factorial(n - 1, onStep)
}
