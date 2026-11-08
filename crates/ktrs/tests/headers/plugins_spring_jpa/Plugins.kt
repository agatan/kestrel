package headers.pluginsspring

annotation class Component
annotation class Entity
@Component annotation class Service

@Component
class Repository(val name: String) {
    fun find(id: Long): String? = null
    val size: Int get() = 0
    private fun hidden(): Int = 1
    internal fun module(): Int = 2
}
@Service
class UserService(private val repository: Repository) {
    fun load(): String = repository.name
    companion object { fun create(): UserService = UserService(Repository("x")) }
}
@Entity
class User(val id: Long, var email: String) {
    var nickname: String? = null
}
@Entity
open class BaseEntity(val version: Int)
@Entity
class Article(val title: String = "untitled")
@Entity
data class Tagged(val tag: String, val weight: Int)
class Plain(val x: Int)
