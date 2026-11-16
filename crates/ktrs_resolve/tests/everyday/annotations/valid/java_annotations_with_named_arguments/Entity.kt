// Valid: Java annotations (source and JDK) take named arguments, unlike other Java functions.
package db

@Tags(value = ["user", "account"], columns = [Column(name = "id", nullable = false)])
class User(
    @field:Column(name = "user_name", length = 64) val name: String,
    @get:Column(nullable = false, name = "email_address") val email: String,
) {
    @java.lang.SuppressWarnings(value = ["unchecked"])
    fun legacyNames(): List<String> = listOf(name)
}

@Tags("plain")
class Plain
