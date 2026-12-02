// The lambdas of Sequence operations are not inline, so they cannot suspend.
package loading

suspend fun load(id: Int): String = "item-$id"

suspend fun loadAll(ids: List<Int>): List<String> = ids.asSequence().map { load(it) }.toList()
