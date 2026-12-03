package example.orderdesk
import example.orderdesk.http.OrderServer
import example.orderdesk.service.OrderService
import example.orderdesk.storage.OrderRepository
import java.nio.file.Path

fun main() {
    val port = System.getenv("PORT")?.toInt() ?: 8000
    val path = Path.of(System.getenv("DATA_PATH") ?: "var/orders.json")
    val server = OrderServer(port, OrderService(OrderRepository(path)))
    server.start()
    Runtime.getRuntime().addShutdownHook(Thread { server.close() })
}
