// A `lateinit` property must not have an initializer.
package tests

class RepositoryTest {
    lateinit var names: MutableList<String> = mutableListOf()
}
