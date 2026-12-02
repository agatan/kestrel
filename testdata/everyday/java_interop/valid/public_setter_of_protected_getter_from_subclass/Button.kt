// Valid: from a subclass, a Java property with a protected getter and a public setter can be
// assigned on another instance (only reading it there is not allowed).
package app

import base.Widget

class Button : Widget() {
    fun copyTo(other: Widget) {
        other.label = label
    }
}
