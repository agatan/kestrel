// Valid: protected members via subclass instances, private members via companions and nested objects.
package widgets

open class Widget(private val id: Int, protected var state: String) {
    protected open fun refresh() {}

    private fun secret(): Int = id * 31

    fun sameAs(other: Widget): Boolean = secret() == other.secret() && id == other.id

    companion object {
        fun idOf(widget: Widget): Int = widget.id + widget.secret()
    }

    object Inspector {
        fun inspect(widget: Widget): String = "${widget.id}:${widget.state}"
    }

    inner class Handle {
        fun touch() {
            state = "touched $id"
            refresh()
        }
    }
}

class Button(id: Int) : Widget(id, "new") {
    fun press(other: Button) {
        state = "pressed"
        other.state = "idle"
        other.refresh()
        refresh()
    }

    public override fun refresh() {
        super.refresh()
    }
}

fun refreshAll(buttons: List<Button>) = buttons.forEach { it.refresh() }
