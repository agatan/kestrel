// Mistake: CoroutineContext is reserved as the type of a context parameter.
import kotlin.coroutines.CoroutineContext

context(context: CoroutineContext)
fun describeJob(): String = context.toString()

fun schedule(block: context(CoroutineContext) () -> Unit) {}
