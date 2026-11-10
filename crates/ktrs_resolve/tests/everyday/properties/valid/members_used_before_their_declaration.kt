// Valid: functions, getters and lambdas may refer to properties declared further down.
package banners

class Banner(text: String) {
    val shout: String get() = title.uppercase()
    private val printer: () -> Unit = { println(title + subtitle) }
    val describe = fun(): String = "$title / $subtitle"

    fun length(): Int = title.length + subtitle.length

    init {
        println(length())
    }

    val title: String = text.trim()
    val subtitle: String by lazy { title.lowercase() }

    init {
        printer()
        println(title.length)
    }
}

val first = second()

fun second(): Int = third + 1

val third: Int get() = 3
