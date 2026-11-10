// A List is not allowed as an annotation parameter (an Array is).
package tagging

annotation class Tags(val values: List<String>)
