// The colon between the property name and its type is missing.
package profile

class Profile(val id: Long) {
    val displayName String = "anonymous"
    val tags: List<String> = emptyList()
}
