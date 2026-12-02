// Array class literals written with a package qualifier are as valid as unqualified ones.
import kotlin.reflect.KClass

fun arrayClasses(): List<KClass<*>> = listOf(
    Array<String>::class,
    kotlin.Array<String>::class,
    kotlin.Array<IntArray?>::class,
    kotlin.Array<Array<Int>>::class,
)

fun javaArrayType(): Class<*> = kotlin.Array<Any>::class.java
