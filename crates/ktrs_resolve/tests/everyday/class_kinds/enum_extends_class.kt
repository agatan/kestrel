// An enum can implement interfaces but not extend a class.
package roles

open class Named(val label: String)

enum class Role : Named("role") { ADMIN, MEMBER }
