// Valid: `!!`, `?.` and `?:` on values that cannot be null are only warnings.
package holders

class Holder(val value: String?) {
    fun length(): Int {
        val text = value!!
        val again = text!!.length
        val safe = text?.length
        val elvis = text ?: "none"
        val name: String = "x"
        val check = name == null
        return again + (safe ?: 0) + elvis.length + (if (check) 1 else 0)
    }
}
