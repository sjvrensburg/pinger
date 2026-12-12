//! Print the agent protocol's JSON Schema:
//! `cargo run -p pinger_agent_protocol --bin schema > docs/agent/protocol.schema.json`

fn main() {
    print!("{}", pinger_agent_protocol::json_schema());
}
