// Valid: `use` on Closeable and AutoCloseable, require/check/error, runCatching.
package reading

import java.io.BufferedReader
import java.io.IOException
import java.io.StringReader

class Lock : AutoCloseable {
    override fun close() {}
}

fun firstLine(text: String): String = BufferedReader(StringReader(text)).use { it.readLine() ?: "" }

fun <T> locked(block: () -> T): T = Lock().use { block() }

fun checked(amount: Long, ready: Boolean): Long {
    require(amount > 0) { "amount must be positive: $amount" }
    check(ready)
    if (amount > 1_000_000) error("too much")
    return amount
}

fun safe(text: String): Int = runCatching { text.toInt() }.getOrElse { if (it is IOException) -1 else 0 }

@Throws(IOException::class)
fun risky(): Nothing = throw IOException("disk")
