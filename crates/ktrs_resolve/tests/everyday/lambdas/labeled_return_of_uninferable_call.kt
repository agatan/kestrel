// A lambda without expected type returns a generic call that nothing gives a type argument.
fun <T> loadSetting(): T = TODO()

fun readTimeout(): Any {
    val reader = read@{
        return@read loadSetting()
    }
    return reader
}
