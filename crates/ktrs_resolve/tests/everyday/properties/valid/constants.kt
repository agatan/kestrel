// Valid: `const` at top level, in objects and companions; constants built from constants.
package endpoints

const val BASE_URL = "https://api.example.org"
const val USERS_URL = BASE_URL + "/users"
const val MAX_UPLOAD_BYTES = 10 * 1024 * 1024
const val GREETING = "max: $MAX_UPLOAD_BYTES"

object Methods {
    const val GET = "GET"
    val SAFE = listOf(GET, "HEAD")
}

class Pager {
    fun pages(total: Int): Int = (total + DEFAULT_PAGE_SIZE - 1) / DEFAULT_PAGE_SIZE

    companion object {
        const val DEFAULT_PAGE_SIZE = 20
        private const val MASK = 0xFF and DEFAULT_PAGE_SIZE
        val startedAt = System.currentTimeMillis() + MASK
    }
}
