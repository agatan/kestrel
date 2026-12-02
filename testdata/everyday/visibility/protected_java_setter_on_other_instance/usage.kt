// A subclass assigns a Java property with a protected setter on an instance that is not of the subclass.
import widgets.Widget

class Button : Widget() {
    fun copyTo(other: Widget) {
        label = "button"
        other.label = label
    }
}
