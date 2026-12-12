//! Headless debug CLI — exercises discovery + login without a GUI.
//!
//! Usage:
//!   xvv-cli discover [seconds]
//!   xvv-cli login <ip> <dev_id> <username> <password>

use std::sync::Arc;
use std::time::Duration;

use xvv_lib::net::discover_svc::{self, DiscoveryConfig};
use xvv_lib::protocol::login;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("discover") => discover(args.get(1)).await,
        Some("login") => login_cmd(&args[1..]).await,
        _ => {
            eprintln!(
                "usage:\n  xvv-cli discover [seconds]\n  xvv-cli login <ip> <dev_id> <username> <password>"
            );
            std::process::exit(2);
        }
    }
}

async fn discover(seconds: Option<&String>) -> Result<(), Box<dyn std::error::Error>> {
    let secs: u64 = seconds.and_then(|s| s.parse().ok()).unwrap_or(8);
    println!("discovering for {secs}s ...");

    let sink: discover_svc::EventSink = Arc::new(|delta| {
        for d in &delta.added {
            println!("  + dev_id={} ip={} mac={} port={}", d.dev_id, d.ip, d.mac, d.main_port);
        }
        for d in &delta.updated {
            println!("  ~ dev_id={} ip={} online={}", d.dev_id, d.ip, d.online);
        }
        for id in &delta.removed {
            println!("  - dev_id={id} offline");
        }
    });

    let handle = discover_svc::spawn(DiscoveryConfig::default(), sink)?;
    tokio::time::sleep(Duration::from_secs(secs)).await;
    handle.stop();
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(())
}

async fn login_cmd(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() != 4 {
        eprintln!("usage: xvv-cli login <ip> <dev_id> <username> <password>");
        std::process::exit(2);
    }
    let ip: std::net::IpAddr = args[0].parse()?;
    let dev_id: u32 = args[1].parse()?;
    let session = login::login(ip, dev_id, &args[2], &args[3], Duration::from_secs(5)).await?;
    println!(
        "login result: ok={} code={} sid={} token={} domain={}",
        session.result.ok, session.result.code, session.sid, session.token, session.domain
    );
    Ok(())
}
