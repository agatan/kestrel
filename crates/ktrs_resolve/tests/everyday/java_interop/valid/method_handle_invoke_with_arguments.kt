// Looks like a spread into a signature polymorphic call, but the spread goes to invokeWithArguments or an ordinary vararg.
import java.lang.invoke.MethodHandle

fun call(handle: MethodHandle, arguments: Array<Any?>): Any? {
    val direct = handle.invoke("a", 1)
    val spread = handle.invokeWithArguments(*arguments)
    return listOf(direct, spread, *arguments)
}
