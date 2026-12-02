// The annotation got a required parameter; a use was not updated.
package routing

annotation class Route(val path: String, val method: String)

class UserController {
    @Route("/users")
    fun list(): List<String> = emptyList()
}
