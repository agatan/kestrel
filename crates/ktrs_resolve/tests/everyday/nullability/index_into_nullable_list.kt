// An element of a nullable list is accessed with brackets.
package results

class Page(val items: List<String>?)

fun first(page: Page): String = page.items[0]
