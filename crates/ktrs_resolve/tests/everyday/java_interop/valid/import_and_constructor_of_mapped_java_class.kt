// Imports and a constructor call of Java classes that Kotlin maps to its own: warnings, not errors.
package everyday.javainterop

import java.util.List
import java.lang.Iterable as JavaIterable
import java.util.ArrayList

fun names(source: List<String>, extra: JavaIterable<String>): ArrayList<String> {
    val copy = ArrayList<String>(source)
    for (name in extra) copy.add(name)
    return copy
}

fun shout(text: String): java.lang.String = java.lang.String(text.uppercase())
