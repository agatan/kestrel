// The parameter type was changed from List to Set; a caller still passes a List.
package permissions

class Role(val name: String, val permissions: Set<String>)

fun adminRole(): Role {
    val permissions = listOf("read", "write", "delete")
    return Role("admin", permissions)
}
