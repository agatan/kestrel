// A secondary constructor was added without delegating to the primary one.
package forms

class Field(val name: String, val required: Boolean) {
    constructor(name: String) {
        println(name)
    }
}
