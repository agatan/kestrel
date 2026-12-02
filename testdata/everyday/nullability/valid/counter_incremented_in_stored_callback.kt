// A nullable counter checked once and then incremented in a stored (not in-place) callback:
// kotlinc keeps the smart cast because `count++` in a lambda body counts as no assignment for
// smart-cast stability (as in kotlinc 2.4), while `count += 1` there would break it.
class Button {
    private val listeners = mutableListOf<() -> Unit>()
    fun onClick(listener: () -> Unit) {
        listeners += listener
    }
    fun click() = listeners.forEach { it() }
}

fun wire(button: Button, start: Int?): Int {
    var count: Int? = start
    if (count != null) {
        button.onClick { count++ }
        button.onClick { --count }
        return count + 1
    }
    return 0
}

fun main() {
    val button = Button()
    println(wire(button, 1))
    button.click()
}
