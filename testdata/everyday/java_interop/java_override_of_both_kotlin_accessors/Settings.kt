// A Java class overrides both accessors of a Kotlin `var`: the pair is the property, not two methods.
open class Settings {
    open var title: String = ""
}

fun rename(panel: TrimmedSettings): String {
    panel.setTitle("audit")
    return panel.getTitle()
}
