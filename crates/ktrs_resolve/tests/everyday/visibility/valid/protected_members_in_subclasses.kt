// Valid: protected members and constructors used from subclasses.
package widgets

open class Widget protected constructor(protected val id: Int) {
    protected open fun invalidate() {}

    protected companion object {
        const val PADDING = 4
    }
}

class Button(id: Int) : Widget(id) {
    fun click(): Int {
        invalidate()
        return id + PADDING
    }

    override fun invalidate() {
        super.invalidate()
    }

    fun sameAs(other: Button): Boolean = id == other.id
}
