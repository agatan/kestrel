// The modifier was typed twice.
package services

class TokenService {
    private private val secret = "s3cr3t"

    fun sign(payload: String): String = payload + secret
}
