// The imported java.util.List is the mutable Java list, not Kotlin's read-only List.
package inventory.items

import java.util.List

fun names(): List<String> = listOf("bolt", "nut")
