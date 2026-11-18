// Looks like a protected setter used from outside, but each receiver is the subclass itself or the setter is public.
import widgets.Widget

open class Counter {
    var count: Int = 0
        protected set

    var total: Int = 0
        private set

    fun add(other: Counter) {
        total += other.total
        other.total = 0
        other.count = 0
    }
}

class Tally : Counter() {
    fun bump(other: Tally) {
        count++
        other.count += count
    }
}

class Button : Widget() {
    fun copyTo(other: Button, any: Widget) {
        label = "button"
        other.label = label
        any.width = other.width
        this.label += "!"
    }
}
