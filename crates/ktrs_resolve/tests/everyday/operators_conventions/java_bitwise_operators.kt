// Kotlin has no `&` and `|` operators: the infix functions `and` and `or` are used instead.
package flags

const val READ = 1
const val WRITE = 2

fun canWrite(flags: Int): Boolean = (flags & WRITE) != 0
