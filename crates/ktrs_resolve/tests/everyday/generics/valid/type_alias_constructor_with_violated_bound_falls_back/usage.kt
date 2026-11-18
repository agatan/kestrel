// Looks like a bound violation through the imported type alias, but its constructor is inapplicable for `Any` and the alias of this package is called.
package report

import storage.Rows

class Table<B>

typealias Rows<K> = Table<K>

val anyRows: Table<Any> = Rows<Any>()
val textRows: storage.Batch<List<String>> = Rows<String>()
