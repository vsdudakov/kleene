import { OrderRepository } from './storage/orders.js';
import { OrderService } from './services/orders.js';
import { createApp } from './http/app.js';
const repository = new OrderRepository(process.env.DATA_PATH || 'var/orders.json');
createApp(new OrderService(repository)).listen(Number(process.env.PORT || 8000), '127.0.0.1');
