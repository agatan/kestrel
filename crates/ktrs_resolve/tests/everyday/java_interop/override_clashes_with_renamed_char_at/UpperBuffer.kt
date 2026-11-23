// Overriding `get` of a Java CharSequence that also declares its own `get(int)` overrides both
// `get` and `charAt` on the JVM.
abstract class UpperBuffer : TextBuffer() {
    override fun get(index: Int): Char = super.get(index).uppercaseChar()
}
