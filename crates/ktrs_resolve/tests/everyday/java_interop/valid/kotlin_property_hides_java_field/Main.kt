// A Kotlin subclass declares a property named like a protected field of its Java base class: kotlinc warns that the field is hidden.
package handlers

class UploadHandler : BaseHandler() {
    val name: String = "upload"

    fun label(): String = "$name: ${describe()}"
}
