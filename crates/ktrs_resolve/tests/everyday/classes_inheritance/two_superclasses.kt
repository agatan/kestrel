// Only one class may appear in the supertype list.
package models

open class Entity(val id: Long)
open class Auditable(val createdBy: String)

class Document(id: Long, author: String) : Entity(id), Auditable(author)
