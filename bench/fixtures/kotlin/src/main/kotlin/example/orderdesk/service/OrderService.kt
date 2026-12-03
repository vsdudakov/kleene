package example.orderdesk.service
import example.orderdesk.domain.NewOrder
import example.orderdesk.domain.Pricing
import example.orderdesk.storage.OrderRepository

class OrderService(private val repository: OrderRepository) {
    fun create(input: NewOrder) = run {
        require(input.customer.isNotBlank()) { "Customer required" }
        repository.create(input.customer.trim(), Pricing.totalCents(input.lines))
    }
    fun list() = repository.list()
}
