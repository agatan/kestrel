// The parameter is called `path`, not `url`.
package routing.named

annotation class Route(val path: String)

class OrderController {
    @Route(url = "/orders")
    fun list(): List<String> = emptyList()
}
