// A protected member is called from unrelated code.
package widgets

open class Widget {
    protected fun invalidate() {}
    fun show() = invalidate()
}

fun refresh(widget: Widget) {
    widget.invalidate()
}
