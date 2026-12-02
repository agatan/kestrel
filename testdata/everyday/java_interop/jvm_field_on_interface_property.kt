// A property of an interface has no backing field, so @JvmField does not apply to it.
package config

interface Defaults {
    @JvmField
    val retries: Int
}
