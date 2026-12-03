use orderdesk_api::{routes::dispatch, service::Service};
use orderdesk_storage::Orders;
use std::io::Read;
fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let address = std::env::var("LISTEN_ADDR").unwrap_or_else(|_| "127.0.0.1:8001".into());
    let database = std::env::var("DATABASE_PATH").unwrap_or_else(|_| "orders.sqlite3".into());
    let mut service = Service { repository: Orders::open(&database)? };
    let server = tiny_http::Server::http(address)?;
    for mut request in server.incoming_requests() {
        let mut body = String::new();
        let read = request.as_reader().take(1_048_577).read_to_string(&mut body);
        let (status, value) = if read.is_err() || body.len() > 1_048_576 {
            (400, serde_json::json!({"error": "Invalid body"}))
        } else {
            dispatch(&mut service, request.method().as_str(), request.url().split('?').next().unwrap_or("/"), &body)
        };
        let response = tiny_http::Response::from_string(value.to_string())
            .with_status_code(status)
            .with_header(tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap());
        request.respond(response)?;
    }
    Ok(())
}
