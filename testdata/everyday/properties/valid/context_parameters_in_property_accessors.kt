// Valid: a property with a context parameter uses it, and other context-dependent members, in its accessors.
package sessions

class Session(val user: String) {
    var visits: Int = 0
}

class Page(val title: String)

context(session: Session)
val Page.heading: String get() = "$title for ${session.user}"

context(_: Session)
private val Page.isPersonal: Boolean
    get() = heading.endsWith("for admin") || heading.isEmpty()

context(session: Session)
var Page.visitCount: Int
    get() = session.visits
    set(value) {
        session.visits = value
    }

context(_: Session)
fun Page.describe(): String = if (isPersonal) "personal $heading" else heading

fun main() {
    with(Session("admin")) {
        val page = Page("Home")
        page.visitCount = page.visitCount + 1
        println(page.describe())
    }
}
