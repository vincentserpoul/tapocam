//! `cargo run -p tapo --example probe -- 192.168.50.240 getDeviceInfo '{"device_info":{"name":["basic_info"]}}'`
//! Reads the password from `TAPO_PASS`.
#![allow(clippy::print_stdout, reason = "CLI example")]

use clap::Parser;

#[derive(Parser)]
struct Args {
    host: String,
    method: String,
    #[arg(default_value = "{}")]
    params: String,
    #[arg(long, env = "TAPO_PASS", hide_env_values = true)]
    password: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("tapo=debug")
        .init();
    let a = Args::parse();
    let client = tapo::Client::new(&a.host, tapo::Credentials::new(&a.password))?;
    // METHOD "legacy": PARAMS is a raw `{"method":"do", ...}` body (without "method").
    let params = serde_json::from_str(&a.params)?;
    let out = if a.method == "legacy" {
        client.call_do(params).await?
    } else {
        client.call(&a.method, params).await?
    };
    println!("{}", serde_json::to_string_pretty(&out)?);
    Ok(())
}
