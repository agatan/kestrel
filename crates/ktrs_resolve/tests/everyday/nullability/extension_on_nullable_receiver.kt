// The extension is declared for String, the receiver is String?.
package slugs

fun String.slug(): String = trim().lowercase().replace(' ', '-')

fun slugOf(title: String?): String = title.slug()
