// Valid look-alike: one copy visibility annotation on a data class; it is redundant with a public constructor.
@ConsistentCopyVisibility
data class Token private constructor(val value: String) {
    companion object {
        fun of(value: String): Token = Token(value)
    }
}

@ExposedCopyVisibility
data class Label(val text: String)
