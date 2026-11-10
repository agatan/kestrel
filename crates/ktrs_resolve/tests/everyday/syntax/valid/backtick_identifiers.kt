// Valid: hard keywords in backticks.
package interop

class Json(val `object`: Map<String, Any?>, val `class`: String)

fun `is`(json: Json, `in`: String): Boolean = json.`class` == `in`

fun `when the class matches it is found`(): Boolean = `is`(Json(emptyMap(), "a"), "a")
