// `plus` and `times` are not infix functions, so they cannot be written between their operands;
// the results still have the types of the operator calls.
fun delayMillis(seconds: Long): Long = seconds * 1000

fun schedule() {
    delayMillis(1 plus 1)
    val total: Long = 2 times 30
    val small: Byte = 1 plus 1
}
