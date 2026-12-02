// The default value of a constructor property has another type than the property.
package settings

class Retry(val attempts: Int = 3, val delayMillis: Long = "250", val jitter: Boolean = false)

fun defaults(): Retry = Retry()
