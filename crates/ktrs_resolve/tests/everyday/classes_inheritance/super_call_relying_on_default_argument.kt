// A super call cannot rely on the default value of a parameter.
package rendering

open class Renderer {
    open fun render(text: String, indent: Int = 2): String = " ".repeat(indent) + text
}

class Quoted : Renderer() {
    override fun render(text: String, indent: Int): String = super.render("\"$text\"")
}
