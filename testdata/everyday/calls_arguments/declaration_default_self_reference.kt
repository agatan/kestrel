// A default cannot read its own uninitialized parameter.
fun read(value: Int = value): Int = value
