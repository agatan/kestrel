// The value has to be taken out of the Optional first.
package lookup

import java.util.Optional

fun nameLength(name: Optional<String>): Int = name.length
