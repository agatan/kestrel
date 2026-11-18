package app.settings

class Settings(val name: String) {
    companion object {
        fun load(): Settings = Settings("app")
    }
}
