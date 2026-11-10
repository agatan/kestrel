// Valid for the compiler (it fails at run time): the map holds Ints, one delegated property is a String.
package rows

class Row(values: Map<String, Int>) {
    val name: String by values
    val count: Int by values
}
