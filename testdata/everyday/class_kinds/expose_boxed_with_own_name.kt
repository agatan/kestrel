// `@JvmExposeBoxed` names: the boxed variant cannot keep the function's own name or its `@JvmName`.
@file:OptIn(ExperimentalStdlibApi::class)

@JvmInline
value class UserId(val raw: Long)

object Users {
    @JvmExposeBoxed("find")
    fun find(id: UserId?): String = id.toString()

    @JvmExposeBoxed("current")
    @JvmName("current")
    fun currentUser(): UserId = UserId(0)

    @JvmExposeBoxed
    @JvmName("anonymous")
    fun anonymousUser(): UserId = UserId(-1)
}
