package example.orderdesk.api;
import example.orderdesk.storage.OrderRepository;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import java.nio.file.Path;
import java.net.URI;
import java.net.http.*;
import static org.junit.jupiter.api.Assertions.*;
class OrderServerTest {
    @TempDir Path directory;
    @Test void httpCreatePersistsAndRejectsBadInput() throws Exception {
        Path path = directory.resolve("orders.json");
        try (var server = new OrderServer(0, new OrderService(new OrderRepository(path)))) {
            server.start();
            var url = URI.create("http://127.0.0.1:" + server.port() + "/api/orders");
            var client = HttpClient.newHttpClient();
            var request = HttpRequest.newBuilder(url).POST(HttpRequest.BodyPublishers.ofString("""
{"customer":" Alice ","lines":[{"sku":"pen","quantity":3}]}
""" )).build();
            assertEquals(201, client.send(request, HttpResponse.BodyHandlers.ofString()).statusCode());
            var orders = new OrderRepository(path).list();
            assertEquals(450, orders.get(0).total_cents()); assertEquals("Alice", orders.get(0).customer());
            var invalid = HttpRequest.newBuilder(url).POST(HttpRequest.BodyPublishers.ofString("{}")).build();
            assertEquals(400, client.send(invalid, HttpResponse.BodyHandlers.ofString()).statusCode());
            assertEquals(1, new OrderRepository(path).list().size());
        }
    }
}
