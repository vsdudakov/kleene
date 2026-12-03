from orderdesk.services.orders import OrderService


class Routes:
    def __init__(self, service: OrderService):
        self.service = service

    def dispatch(self, method: str, path: str, body=None):
        if method == "GET" and path == "/api/health":
            return 200, {"status": "ok"}
        if method == "GET" and path == "/api/products":
            return 200, self.service.catalog()
        if method == "GET" and path == "/api/orders":
            return 200, self.service.list()
        if method == "POST" and path == "/api/orders":
            if not isinstance(body, dict):
                return 400, {"error": "Expected an object"}
            try:
                return 201, self.service.create(body)
            except (ValueError, TypeError):
                return 400, {"error": "Invalid order"}
        return 404, {"error": "Not found"}
