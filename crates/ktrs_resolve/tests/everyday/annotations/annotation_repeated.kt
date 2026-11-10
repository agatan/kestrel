// The annotation is not repeatable.
package security

annotation class RequiresRole(val role: String)

class AdminController {
    @RequiresRole("admin")
    @RequiresRole("auditor")
    fun audit(): String = "log"
}
