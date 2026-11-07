package fx.kt

data class Point<T : Comparable<T>>(val x: T, var y: Int?) {
    companion object { const val ZERO = 0 }
    suspend fun s(): Unit = Unit
    inline fun <reified R> r(block: (T) -> R): R = block(x)
}

sealed interface Expr
object Lit : Expr
enum class E { A, B }
typealias Alias = Map<String, Int>

fun lambdaHolder(): () -> Int = { 1 }
