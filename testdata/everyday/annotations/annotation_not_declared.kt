// The annotation is used without an import (or the dependency is missing).
package services

class TransferService {
    @Transactional
    fun transfer(from: Long, to: Long, amount: Long) {}
}
