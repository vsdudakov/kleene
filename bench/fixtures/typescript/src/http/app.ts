import type { OrderService } from "../services/orders.js";
import { createServer } from 'node:http';
export function createApp(service: OrderService) {
  return createServer(async (request, response) => {
    response.setHeader('Content-Type', 'application/json');
    try {
      const path = new URL(request.url || '/', 'http://localhost').pathname;
      if (request.method === 'GET' && path === '/api/orders') {
        response.end(JSON.stringify(service.list())); return;
      }
      if (request.method === 'GET' && path === '/api/health') {
        response.end(JSON.stringify({ status: 'ok' })); return;
      }
      if (request.method === 'POST' && path === '/api/orders') {
        let data = '';
        for await (const chunk of request) {
          data += chunk;
          if (Buffer.byteLength(data) > 1048576) throw new Error('Body too large');
        }
        const input = JSON.parse(data);
        const order = service.create(input);
        response.writeHead(201); response.end(JSON.stringify(order)); return;
      }
      response.writeHead(404); response.end(JSON.stringify({ error: 'Not found' }));
    } catch {
      response.writeHead(400); response.end(JSON.stringify({ error: 'Invalid order' }));
    }
  });
}
