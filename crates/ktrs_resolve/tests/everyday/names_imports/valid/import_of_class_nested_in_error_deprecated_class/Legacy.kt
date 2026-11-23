// The import of a class nested two levels inside a class deprecated with level ERROR: a warning until 2.5.
package everyday.imports.legacy

@Deprecated("Use the new api", level = DeprecationLevel.ERROR)
class LegacyApi {
    class Requests {
        class Page(val number: Int)
    }
}
