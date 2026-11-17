// A boxed Java type as a type argument of an array class literal compiles, with a warning.
fun integerArrayClass(): Class<*> = Array<Integer>::class.java

fun nestedIntegerArrayClass(): Any = Array<Array<Integer>>::class

fun contravariantIntegerArrayClass(): Any = Array<in Integer>::class

fun integerClass(): Any = java.lang.Integer::class
