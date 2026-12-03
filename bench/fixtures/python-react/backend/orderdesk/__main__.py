import json
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit
from orderdesk.api.routes import Routes
from orderdesk.services.orders import OrderService
from orderdesk.storage.orders import OrderRepository


def make_server(address, database):
    repository = OrderRepository(database)
    routes = Routes(OrderService(repository))

    class Handler(BaseHTTPRequestHandler):
        def handle_request(self):
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if length < 0 or length > 1_048_576:
                    raise ValueError("Invalid body size")
                body = json.loads(self.rfile.read(length)) if length else None
                status, result = routes.dispatch(
                    self.command, urlsplit(self.path).path, body
                )
            except (ValueError, UnicodeDecodeError):
                status, result = 400, {"error": "Invalid JSON"}
            encoded = json.dumps(result).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(encoded)))
            self.end_headers()
            self.wfile.write(encoded)

        do_GET = handle_request
        do_POST = handle_request

    return HTTPServer(address, Handler), repository


if __name__ == "__main__":
    server, repository = make_server(
        ("127.0.0.1", int(os.getenv("PORT", "8000"))),
        os.getenv("DATABASE_PATH", "orders.sqlite3"),
    )
    try:
        server.serve_forever()
    finally:
        server.server_close()
        repository.close()
