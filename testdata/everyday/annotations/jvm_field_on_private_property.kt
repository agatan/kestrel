// @JvmField on a private property makes no sense.
package holders

class Holder {
    @JvmField
    private val secret = "s3cr3t"

    fun reveal(): String = secret
}
