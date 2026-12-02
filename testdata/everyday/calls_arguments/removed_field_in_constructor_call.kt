// The field `middleName` was removed from the data class; a constructor call still sets it.
package people

data class Person(val firstName: String, val lastName: String)

fun sample(): Person = Person(firstName = "Ada", middleName = "King", lastName = "Lovelace")
