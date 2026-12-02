// A read-only property cannot have a setter.
package profile

class Profile {
    val nickname: String = ""
        set(value) {
            field = value.trim()
        }
}
