// An abstract function cannot have a body.
package renderers

abstract class Renderer {
    abstract fun render(text: String): String {
        return text
    }
}
