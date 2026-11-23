// Valid: `get` overrides the Java `charAt` when the Java class has no `get(int)` of its own.
abstract class UpperPlainBuffer : PlainBuffer() {
    override fun get(index: Int): Char = super.get(index).uppercaseChar()
}
