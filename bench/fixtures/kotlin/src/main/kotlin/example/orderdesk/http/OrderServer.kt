package example.orderdesk.http

import com.fasterxml.jackson.core.JsonProcessingException
import com.fasterxml.jackson.module.kotlin.jacksonObjectMapper
import com.fasterxml.jackson.module.kotlin.readValue
import com.sun.net.httpserver.HttpExchange
import com.sun.net.httpserver.HttpServer
import example.orderdesk.domain.NewOrder
import example.orderdesk.service.OrderService
import java.net.InetSocketAddress
import java.io.IOException

class OrderServer(port: Int, service: OrderService) : AutoCloseable {
    private val json = jacksonObjectMapper()
    private val server = HttpServer.create(InetSocketAddress("127.0.0.1", port), 0)
    val port: Int get() = server.address.port
    init {
        server.createContext("/api/orders") { exchange ->
            try {
                if (exchange.requestURI.path != "/api/orders") send(exchange, 404, mapOf("error" to "Not found"))
                else when (exchange.requestMethod) {
                    "GET" -> send(exchange, 200, service.list())
                    "POST" -> {
                        val body = exchange.requestBody.readNBytes(1_048_577)
                        require(body.size <= 1_048_576) { "Body too large" }
                        send(exchange, 201, service.create(json.readValue<NewOrder>(body)))
                    }
                    else -> send(exchange, 405, mapOf("error" to "Method not allowed"))
                }
            } catch (error: JsonProcessingException) { send(exchange, 400, mapOf("error" to "Invalid JSON"))
            } catch (error: IllegalArgumentException) { send(exchange, 400, mapOf("error" to "Invalid order"))
            } catch (error: ArithmeticException) { send(exchange, 400, mapOf("error" to "Total overflow"))
            } catch (error: IOException) { send(exchange, 500, mapOf("error" to "Storage unavailable"))
            } finally { exchange.close() }
        }
    }
    private fun send(exchange: HttpExchange, status: Int, body: Any) {
        val bytes = json.writeValueAsBytes(body)
        exchange.responseHeaders.set("Content-Type", "application/json")
        exchange.sendResponseHeaders(status, bytes.size.toLong())
        exchange.responseBody.write(bytes)
    }
    fun start() = server.start()
    override fun close() = server.stop(0)
}
