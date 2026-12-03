test:
	cargo test --workspace --locked
check:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
run:
	cargo run -p orderdesk-api --locked
