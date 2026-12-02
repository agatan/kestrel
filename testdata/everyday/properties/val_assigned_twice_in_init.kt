// The `init` block assigns a property that already has an initializer.
package tokens

class Token(raw: String) {
    val value: String = raw

    init {
        value = raw.trim()
    }
}
