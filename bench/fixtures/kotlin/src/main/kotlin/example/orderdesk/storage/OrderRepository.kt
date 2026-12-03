package example.orderdesk.storage

import com.fasterxml.jackson.module.kotlin.jacksonObjectMapper
import com.fasterxml.jackson.module.kotlin.readValue
import example.orderdesk.domain.Order
import java.nio.file.Files
import java.nio.file.Path
import java.nio.file.StandardCopyOption

class OrderRepository(private val path: Path) {
    private val json = jacksonObjectMapper()
    private var orders: List<Order> = if (Files.exists(path)) json.readValue(path.toFile()) else emptyList()
    @Synchronized fun list(): List<Order> = orders.reversed()
    @Synchronized fun create(customer: String, total: Long): Order {
        val order = Order(orders.size + 1L, customer, total)
        val next = orders + order
        Files.createDirectories(path.toAbsolutePath().parent)
        val temporary = path.resolveSibling(path.fileName.toString() + ".tmp")
        json.writeValue(temporary.toFile(), next)
        Files.move(temporary, path, StandardCopyOption.REPLACE_EXISTING)
        orders = next
        return order
    }
}
