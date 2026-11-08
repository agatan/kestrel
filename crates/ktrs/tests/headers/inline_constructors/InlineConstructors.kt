package headers.inlineconstructors

import java.util.UUID

@JvmInline
value class Token(val value: UUID) {
    constructor(text: String) : this(UUID.fromString(text))
    constructor(high: Long, low: Long = 0) : this(UUID(high, low))
    private constructor(seed: Int) : this(seed.toLong())
    override fun toString(): String = value.toString()
    companion object
}

@JvmInline
value class Count(val value: Int) {
    constructor(text: String) : this(text.length)
    override fun toString() = value.toString()
    companion object {
        fun zero() = Count(0)
    }
}
