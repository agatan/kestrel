// Valid: a Java class already chose its superclass method over an interface default of the same name.
interface Section : Titled

class SettingsSection : Section, Panel()

fun rename(section: SettingsSection) {
    section.setTitle("Settings")
}
