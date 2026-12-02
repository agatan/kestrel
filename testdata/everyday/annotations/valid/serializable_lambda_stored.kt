// Valid: `@JvmSerializableLambda` on lambdas that are stored or passed to a non-inline function.
import java.io.Serializable

fun store(handler: () -> Unit): Serializable? = handler as? Serializable

val onStart: () -> Unit = @JvmSerializableLambda { println("start") }

fun register(): Serializable? = store(@JvmSerializableLambda { println("stop") })
