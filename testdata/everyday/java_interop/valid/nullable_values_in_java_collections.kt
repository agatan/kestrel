// Valid: nullable values go into Java collections made with nullable type arguments, and through views whose `put` keeps flexible types (AbstractMap, Properties).
package settings

import java.util.AbstractMap
import java.util.HashMap
import java.util.Properties

fun collect(key: String, value: String?): Int {
    val optional = HashMap<String, String?>()
    optional.put(key, value)
    val view: AbstractMap<String, String> = HashMap<String, String>()
    view.put(key, value)
    val props = Properties()
    props.put(key, value)
    val names = java.util.ArrayList<String?>()
    names.add(value)
    return optional.size + view.size + props.size + names.size
}
