// Only functions can be `suspend`.
package status

class Health {
    suspend val isUp: Boolean = true
}
