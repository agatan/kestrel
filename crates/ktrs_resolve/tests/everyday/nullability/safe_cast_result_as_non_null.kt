// `as?` yields null when the cast fails.
package payload

fun count(payload: Map<String, Any>): Int = payload["count"] as? Int
