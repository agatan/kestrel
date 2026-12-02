// The parameter is an Int.
package resilience

annotation class Retry(val times: Int)

class Client {
    @Retry(times = "3")
    fun call(): String = "ok"
}
