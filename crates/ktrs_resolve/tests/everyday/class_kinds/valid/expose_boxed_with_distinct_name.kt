// Valid: the boxed variant of a function taking or returning a value class gets its own name.
@file:OptIn(ExperimentalStdlibApi::class)

@JvmInline
value class UserId(val raw: Long)

object Users {
    @JvmExposeBoxed("findBoxed")
    fun find(id: UserId?): String = id.toString()

    @JvmExposeBoxed
    fun rename(id: UserId, name: String): String = "$id $name"

    @JvmExposeBoxed("currentBoxed")
    fun currentUser(): UserId = UserId(0)
}
