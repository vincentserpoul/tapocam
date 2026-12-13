//! `cargo run -p tapo --example download -- 192.168.50.240 <start> <end> out.ts [channel]`
//! Saves an SD-card range (unix seconds) as MPEG-TS. Password from `TAPO_PASS`.
#![allow(clippy::print_stdout, reason = "CLI example")]

use clap::Parser;
use serde_json::json;
use tokio::io::AsyncWriteExt as _;

#[derive(Parser)]
struct Args {
    host: String,
    start: u64,
    end: u64,
    out: String,
    #[arg(default_value_t = 0)]
    channel: u32,
    #[arg(long, env = "TAPO_PASS", hide_env_values = true)]
    password: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter("tapo=info")
        .init();
    let a = Args::parse();
    let mut s = tapo::MediaSession::connect(&a.host, &a.password).await?;
    s.request(json!({"download": {"client_id": 1, "channels": [a.channel], "media_type": 0,
        "start_time": a.start.to_string(), "end_time": a.end.to_string(), "player_id": "tapocam"}, "method": "get"}))
        .await?;
    let mut f = tokio::fs::File::create(&a.out).await?;
    let mut bytes = 0_usize;
    while let Some(part) = s.recv().await {
        let part = part?;
        if let Some(j) = part.json() {
            println!("json: {j}");
            if j.pointer("/params/status").and_then(|v| v.as_str()) == Some("finished") {
                break;
            }
            continue;
        }
        if let (Some(sess), Some(seq)) = (part.session, part.seq) {
            s.ack(sess, seq).await?;
        }
        if part.mime == "video/mp2t" {
            bytes = bytes.saturating_add(part.data.len());
            f.write_all(&part.data).await?;
        }
    }
    println!("wrote {bytes} bytes");
    Ok(())
}
