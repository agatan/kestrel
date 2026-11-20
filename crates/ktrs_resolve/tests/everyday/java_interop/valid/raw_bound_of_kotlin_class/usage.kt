// Valid: a Java type parameter bounded by a raw Kotlin generic class; the value is mixed with null.
interface Element
interface Stub<T : Element>

fun stubOf(child: Holder<*>, wanted: Boolean): Any? {
    val stub = if (wanted) child.stub else null
    return listOf(child.stub, null).firstOrNull() ?: stub
}
