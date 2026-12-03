import json
import select
import subprocess
import sys
import unittest
from urllib.error import HTTPError
from urllib.request import Request, urlopen


class HttpTests(unittest.TestCase):
    def test_order_roundtrip_over_http(self):
        code = "from orderdesk.__main__ import make_server; server, db = make_server(('127.0.0.1', 0), ':memory:'); print(server.server_address[1], flush=True); server.serve_forever()"
        process = subprocess.Popen(
            [sys.executable, "-c", code],
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
        )
        try:
            self.assertTrue(
                select.select([process.stdout], [], [], 5)[0], "Server did not start"
            )
            port = int(process.stdout.readline())
            url = f"http://127.0.0.1:{port}/api/orders"
            data = json.dumps(
                {"customer": "Alice", "lines": [{"sku": "notebook", "quantity": 3}]}
            ).encode()
            with urlopen(
                Request(url, data=data, headers={"Content-Type": "application/json"}),
                timeout=5,
            ) as response:
                self.assertEqual(response.status, 201)
                self.assertEqual(json.load(response)["total_cents"], 2100)
            with urlopen(url, timeout=5) as response:
                self.assertEqual(len(json.load(response)), 1)
            with self.assertRaises(HTTPError) as caught:
                urlopen(Request(url, data=b"{broken"), timeout=5)
            self.assertEqual(caught.exception.code, 400)
            caught.exception.close()
        finally:
            process.terminate()
            process.wait(timeout=5)
            process.stdout.close()
