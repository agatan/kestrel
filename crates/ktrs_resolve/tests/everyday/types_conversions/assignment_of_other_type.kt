// A `var` inferred as Int is later assigned a String.
package report

fun render(count: Int): String {
    var label = count
    if (count > 99) {
        label = "99+"
    }
    return label.toString()
}
