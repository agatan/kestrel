// Valid look-alike: the lambda is invoked on the restricted receiver of the enclosing lambda.
import kotlin.coroutines.RestrictsSuspension

@RestrictsSuspension
class Generator {
    suspend fun emit(value: Int) {}
}

val fill: suspend Generator.(Int) -> Unit = { emit(it) }

fun generate(block: suspend Generator.() -> Unit) {}

fun run() {
    generate {
        emit(1)
        fill(3)
    }
}
