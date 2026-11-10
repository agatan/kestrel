// The last expression of the lambda is a String, the function type promises an Int.
package suppliers

class Config {
    val retries: () -> Int = { System.getProperty("retries") ?: "3" }
}
