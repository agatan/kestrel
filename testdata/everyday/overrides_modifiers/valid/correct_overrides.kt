// Valid: overrides with covariant return types, a `var` overriding a `val`, wider visibility.
package tags

interface TagSource {
    val name: String
    fun tags(): Collection<String>
    fun first(): String? = tags().firstOrNull()
}

open class StaticTags(private val values: List<String>) : TagSource {
    override var name: String = "static"
    override fun tags(): List<String> = values
    override fun first(): String = values.first()
    protected open fun count(): Int = values.size
}

class CountedTags(values: List<String>) : StaticTags(values) {
    public override fun count(): Int = super.count() + 1
    final override fun tags(): List<String> = super.tags().sorted()
}
