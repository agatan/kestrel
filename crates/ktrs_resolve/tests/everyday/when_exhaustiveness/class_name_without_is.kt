// A class in a branch condition needs `is`; only objects can be compared directly.
package results.checks

sealed class Result
class Success(val value: String) : Result()
object Empty : Result()

fun describe(result: Result): String = when (result) {
    Success -> "success"
    Empty -> "empty"
}
