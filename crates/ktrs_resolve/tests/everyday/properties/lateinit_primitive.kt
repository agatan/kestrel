// `lateinit` is not allowed for primitive types.
package workers

class Worker {
    lateinit var name: String
    lateinit var retries: Int
}
