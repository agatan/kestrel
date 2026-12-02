// Valid: annotations with targets, arrays, varargs, class literals, nested annotations and constants.
package routing

import kotlin.reflect.KClass

const val USERS = "/users"

@Target(AnnotationTarget.FUNCTION, AnnotationTarget.CLASS)
@Retention(AnnotationRetention.RUNTIME)
annotation class Route(val path: String, val methods: Array<String> = ["GET"], val secured: Boolean = false)

annotation class Handles(vararg val types: KClass<*>)

annotation class Meta(val route: Route, val weight: Int = 1 + 2)

@Repeatable
annotation class RequiresRole(val role: String)

@Route(USERS + "/all")
class UserController {
    @Route(path = USERS, methods = ["GET", "HEAD"], secured = true)
    @RequiresRole("admin")
    @RequiresRole("auditor")
    fun list(): List<String> = emptyList()

    @Handles(String::class, Int::class)
    @Meta(Route("/meta", arrayOf("POST")))
    fun handle(value: Any) {}
}
