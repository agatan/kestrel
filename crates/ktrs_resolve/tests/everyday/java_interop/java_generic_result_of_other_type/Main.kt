// The Java method returns a list of Strings.
package app

import legacy.TagStore

fun tagIds(store: TagStore): List<Int> = store.tags()
