// A private member cannot be abstract.
package templates

abstract class Template {
    private abstract fun body(): String

    fun render(): String = "<html>${body()}</html>"
}
