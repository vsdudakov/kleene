package example.orderdesk
import example.orderdesk.http.OrderServer
import example.orderdesk.service.OrderService
import example.orderdesk.storage.OrderRepository
import java.net.URI
import java.net.http.*
import java.nio.file.Path
import org.junit.jupiter.api.io.TempDir
import kotlin.test.*
class OrderServerTest {
    @TempDir lateinit var directory: Path
    @Test fun httpRoundtrip() {
        val path = directory.resolve("orders.json")
        OrderServer(0, OrderService(OrderRepository(path))).use { server ->
            server.start()
            val url = URI.create("http://127.0.0.1:${server.port}/api/orders")
            val client = HttpClient.newHttpClient()
            val body = """{"customer":" Alice ","lines":[{"sku":"pen","quantity":3}]}"""
            val request = HttpRequest.newBuilder(url).POST(HttpRequest.BodyPublishers.ofString(body)).build()
            assertEquals(201, client.send(request, HttpResponse.BodyHandlers.ofString()).statusCode())
            assertEquals(450L, OrderRepository(path).list().single().total_cents)
            val invalid = HttpRequest.newBuilder(url).POST(HttpRequest.BodyPublishers.ofString("{}")).build()
            assertEquals(400, client.send(invalid, HttpResponse.BodyHandlers.ofString()).statusCode())
        }
    }
}
