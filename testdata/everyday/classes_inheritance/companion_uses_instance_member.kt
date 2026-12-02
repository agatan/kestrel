// The companion object has no instance of the class.
package users

class User(val name: String) {
    companion object {
        fun describe(): String = "user $name"
    }
}
