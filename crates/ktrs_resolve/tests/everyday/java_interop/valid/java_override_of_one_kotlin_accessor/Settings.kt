// Valid: a Java class overrides one accessor of a Kotlin `var` only, so the accessor stays callable by its method name.
open class Settings {
    open var title: String = ""
    open var owner: String = ""
}

fun rename(panel: AuditedSettings): String {
    panel.setTitle("audit")
    panel.title = "audit log"
    return panel.getOwner() + panel.owner
}
