// Valid: JDK classes used from Kotlin: class literals, streams, Optional, time, backticked members, overload choice.
package jdk

import java.io.File
import java.time.Duration
import java.time.LocalDate
import java.util.Optional
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

fun loggerNameFor(type: Class<*>): String = type.simpleName

fun demo(path: String, name: Optional<String>, title: String?): String {
    val builder = StringBuilder()
    builder.append(title).append(null as String?).append(1).append('c')
    val large = File(path).length() > 1_000_000 && File(path).isFile
    val length = name.map { it.length }.orElse(0) + name.orElse("").length
    val date = LocalDate.of(2024, 1, 31).plusDays(1)
    val cache = ConcurrentHashMap<String, Int>()
    cache.computeIfAbsent(path) { it.length }
    val upper = listOf("a", "b").stream().map { it.uppercase() }.toList()
    Thread.sleep(Duration.ofMillis(1).toMillis())
    TimeUnit.MILLISECONDS.sleep(1)
    System.`in`.available()
    System.out.println(builder)
    return loggerNameFor(String::class.java) + large + length + date.year + upper + cache.size + path.javaClass.name
}
