// The package is java.util, not java.utils.
package ids

import java.utils.UUID

fun newId(): String = UUID.randomUUID().toString()
