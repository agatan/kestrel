// Valid: a Java subclass narrows only the getter; the property stays writable through the inherited setter.
package app

import legacy.ui.ListWidget

fun reset(widget: ListWidget<String>, items: List<String>) {
    widget.items = items
}
