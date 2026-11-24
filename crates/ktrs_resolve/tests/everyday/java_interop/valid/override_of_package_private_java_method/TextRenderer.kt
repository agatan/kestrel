// Valid: a Kotlin class in the same package overrides package-private Java methods; the
// overrides are protected (the normalized package visibility), which is not a weaker access.
class TextRenderer : Renderer() {
    override fun render(value: Any?): String = value.toString()

    override fun reset() {}
}
