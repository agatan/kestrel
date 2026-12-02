// Valid: Java overloads chosen by numeric type, Char vs Int, varargs vs single, arrays, SAM vs Callable.
package app

import legacy.Over
import java.util.concurrent.Callable

fun demo(over: Over, count: Int, maybe: Int?): List<String> = listOf(
    over.width(1), over.width(count), over.width(1L),
    over.ratio(1f), over.ratio(1.0),
    over.symbol('c'), over.symbol(1),
    over.any("s"), over.any(1), over.any(null as String?),
    over.items(1), over.items(1, 2), over.items(),
    over.array(intArrayOf(1)), over.array(arrayOf(1)),
    over.boxed(1), over.boxed(maybe), over.boxed("s"),
    over.mixed(1, "s"), over.mixed(maybe, "s"), over.mixed(1, 2),
    over.run(Runnable { }), over.run(Callable { 1 }), over.run { },
)
