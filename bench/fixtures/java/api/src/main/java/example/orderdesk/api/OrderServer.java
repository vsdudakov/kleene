package example.orderdesk.api;
import com.fasterxml.jackson.databind.ObjectMapper;
import com.fasterxml.jackson.core.JsonProcessingException;
import com.sun.net.httpserver.*;
import example.orderdesk.domain.NewOrder;
import example.orderdesk.storage.OrderRepository;
import java.io.IOException;
import java.net.InetSocketAddress;
import java.nio.file.Path;
import java.util.Map;
public final class OrderServer implements AutoCloseable {
    private final HttpServer server;
    private final ObjectMapper json = new ObjectMapper();
    public OrderServer(int port, OrderService service) throws IOException {
        server = HttpServer.create(new InetSocketAddress("127.0.0.1", port), 0);
        server.createContext("/api/orders", exchange -> {
            try {
                if (!exchange.getRequestURI().getPath().equals("/api/orders")) { send(exchange, 404, Map.of("error", "Not found")); return; }
                switch (exchange.getRequestMethod()) {
                    case "GET" -> send(exchange, 200, service.list());
                    case "POST" -> {
                        byte[] body = exchange.getRequestBody().readNBytes(1_048_577);
                        if (body.length > 1_048_576) throw new IllegalArgumentException("Body too large");
                        send(exchange, 201, service.create(json.readValue(body, NewOrder.class)));
                    }
                    default -> send(exchange, 405, Map.of("error", "Method not allowed"));
                }
            } catch (JsonProcessingException | IllegalArgumentException | ArithmeticException error) {
                send(exchange, 400, Map.of("error", "Invalid order"));
            } catch (IOException error) { send(exchange, 500, Map.of("error", "Storage unavailable")); }
            finally { exchange.close(); }
        });
    }
    private void send(HttpExchange exchange, int status, Object body) throws IOException {
        byte[] bytes = json.writeValueAsBytes(body);
        exchange.getResponseHeaders().set("Content-Type", "application/json");
        exchange.sendResponseHeaders(status, bytes.length);
        exchange.getResponseBody().write(bytes);
    }
    public void start() { server.start(); }
    public int port() { return server.getAddress().getPort(); }
    public void close() { server.stop(0); }
    public static void main(String[] args) throws IOException {
        int port = Integer.parseInt(System.getenv().getOrDefault("PORT", "8000"));
        var repository = new OrderRepository(Path.of(System.getenv().getOrDefault("DATA_PATH", "var/orders.json")));
        var app = new OrderServer(port, new OrderService(repository)); app.start();
        Runtime.getRuntime().addShutdownHook(new Thread(app::close));
    }
}
