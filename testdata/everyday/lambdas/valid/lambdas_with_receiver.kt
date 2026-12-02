// Valid: scope functions and builders; `this` and `it` in the right places.
package rendering

class Html {
    private val parts = mutableListOf<String>()
    fun tag(name: String, body: Html.() -> Unit = {}) {
        parts.add("<$name>")
        body()
        parts.add("</$name>")
    }
    fun text(value: String) { parts.add(value) }
    override fun toString(): String = parts.joinToString("")
}

fun html(body: Html.() -> Unit): String = Html().apply(body).toString()

fun render(items: List<String>): String = buildString {
    for (item in items) {
        append(item).append('\n')
    }
    items.firstOrNull()?.let { append(it.length) }
} + html {
    tag("ul") {
        items.forEach { item -> tag("li") { text(item) } }
    }
} + with(items) { size.toString() } + items.run { last() } + items.also { println(it) }.size
