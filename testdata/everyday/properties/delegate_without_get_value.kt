// The class used as a delegate has no getValue operator.
package prefs

class Preference(val key: String, val default: String)

class Settings {
    val theme: String by Preference("theme", "light")
}
