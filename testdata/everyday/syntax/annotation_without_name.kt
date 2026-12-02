// A dangling `@` left over from a removed annotation.
package api

class UserController {
    @
    fun list(): List<String> = emptyList()
}
