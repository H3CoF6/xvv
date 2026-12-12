// Temporary talk check: open the mic, speak to the camera, report counters.
use std::time::Duration;

use xvv_lib::net::talk_svc::{self, TalkConfig};
use xvv_lib::protocol::login;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ip: std::net::IpAddr = args[0].parse()?;
    let dev_id: u32 = args[1].parse()?;
    let session = login::login(ip, dev_id, &args[2], &args[3], Duration::from_secs(5)).await?;
    println!("login ok={}", session.result.ok);
    let mic = match xvv_lib::mic::start() {
        Ok(m) => m,
        Err(e) => {
            println!("microphone unavailable: {e}");
            return Ok(());
        }
    };
    let handle = talk_svc::spawn(
        TalkConfig { ip, dev_id, handle: session.sid },
        mic,
    )?;
    for _ in 0..8 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let info = handle.info();
        println!("running={} linked={} blocks={}", info.running, info.linked, info.blocks_sent);
        if !info.running {
            break;
        }
    }
    handle.stop();
    tokio::time::sleep(Duration::from_millis(300)).await;
    Ok(())
}
