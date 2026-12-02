// `@JvmSerializableLambda` on a lambda that is inlined (an argument of `run`), or on something
// that is not a lambda.
import java.io.Serializable

fun handlers(): List<Any> {
    val inlined = run @JvmSerializableLambda { "done" }
    val notALambda = @JvmSerializableLambda Runnable { println(inlined) }
    return listOf(inlined, notALambda)
}

fun store(handler: () -> Unit): Serializable? = handler as? Serializable
