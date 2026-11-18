// An array is spread into MethodHandle.invoke: a signature polymorphic call passes its arguments as written.
import java.lang.invoke.MethodHandle

fun call(handle: MethodHandle, arguments: Array<Any?>): Any? {
    return handle.invoke(*arguments)
}
