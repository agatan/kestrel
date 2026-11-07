@file:JvmMultifileClass
@file:JvmName("MultiFacade")
package fx.kt

fun topLevel(x: Int = 1): String = "a$x"
val topProp: List<String?> get() = listOf()
