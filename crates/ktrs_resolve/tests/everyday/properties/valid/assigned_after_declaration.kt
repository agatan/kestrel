// Valid: properties declared first and assigned in `init` blocks and constructors below them.
package config

class Limits(raw: Map<String, String>) {
    val timeout: Int
    val retries: Int
    var label: String

    init {
        timeout = raw["timeout"]?.toInt() ?: 30
        label = "limits"
    }

    val total: Int

    init {
        retries = raw["retries"]?.toInt() ?: 3
        total = timeout * retries
    }
}

class Range {
    val low: Int
    val high: Int

    constructor(low: Int, high: Int) {
        this.low = low
        this.high = high
    }

    constructor(single: Int) : this(single, single)
}
