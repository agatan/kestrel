// The `init` block runs before the property below it is initialized.
package banners

class Banner(text: String) {
    init {
        println(title.length)
    }

    val title: String = text.trim()
}
