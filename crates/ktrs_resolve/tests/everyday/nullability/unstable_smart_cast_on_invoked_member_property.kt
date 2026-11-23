// The null check of a mutable property of another object does not hold at the call of its value.
class Button {
    var onClick: (() -> Unit)? = null
}

class Screen(private val button: Button) {
    fun press() {
        if (button.onClick != null) {
            button.onClick()
        }
    }
}

fun main() {
    val button = Button()
    button.onClick = { println("clicked") }
    Screen(button).press()
}
