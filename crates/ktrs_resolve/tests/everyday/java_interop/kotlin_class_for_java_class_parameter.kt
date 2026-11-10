// A Java API expects `Class`, not `KClass`: `.java` is missing.
package logging

fun loggerNameFor(type: Class<*>): String = type.simpleName

class OrderService {
    private val loggerName = loggerNameFor(OrderService::class)
}
