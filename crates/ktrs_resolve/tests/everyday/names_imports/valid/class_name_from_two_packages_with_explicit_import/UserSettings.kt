package user.settings

class Settings(val user: String) {
    companion object {
        fun load(): Settings = Settings("user")
    }
}
