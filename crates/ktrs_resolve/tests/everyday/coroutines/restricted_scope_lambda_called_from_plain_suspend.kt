// Mistake: a suspend lambda with a restricted receiver is invoked on that receiver outside the restricted scope.
import kotlin.coroutines.RestrictsSuspension

@RestrictsSuspension
class Generator {
    suspend fun emit(value: Int) {}
}

val fill: suspend Generator.(Int) -> Unit = { emit(it) }

suspend fun run(generator: Generator) {
    generator.fill(3)
}
