// Valid: the builder's type argument is inferred from all its uses in the lambda, the property
// assignments included, so an Int assigned after a String widens it instead of failing.
package forms

interface Field<T : Any> {
    var current: T
    fun suggest(value: T)
}

class SimpleField<T : Any> : Field<T> {
    private var stored: T? = null
    override var current: T
        get() = stored ?: error("no value")
        set(value) { stored = value }
    override fun suggest(value: T) { stored = value }
}

fun <T : Any> field(init: Field<T>.() -> Unit): Field<T> = SimpleField<T>().apply(init)

fun ageField(remembered: Boolean): Field<*> = field {
    suggest("unknown")
    current = 18
    if (remembered) {
        current = 30
    }
}
