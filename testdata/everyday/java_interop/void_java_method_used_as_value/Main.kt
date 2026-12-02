// The Java method returns void.
package app

import legacy.Repository

fun save(repository: Repository, name: String): String {
    val id: String = repository.save(name)
    return id
}
