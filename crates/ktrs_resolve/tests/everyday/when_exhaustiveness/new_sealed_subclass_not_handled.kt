// A new subclass of the sealed class is not covered.
package results

sealed class Result
class Success(val value: String) : Result()
class Failure(val error: Throwable) : Result()
class Timeout(val afterMillis: Long) : Result()

fun describe(result: Result): String = when (result) {
    is Success -> result.value
    is Failure -> result.error.message ?: "failed"
}
