//! Live device integration check (ignored by default).
//!
//! Run against a real camera on the LAN:
//! ```bash
//! XVV_TEST_IP=192.168.1.103 XVV_TEST_DEVID=62017641 XVV_TEST_USER=h3cof6 \
//! XVV_TEST_PASSWORD='...' cargo test -p xvv --test live_stream -- --ignored --nocapture
//! ```
//!
//! It logs in, starts a stream through the same `stream_svc` code the Tauri
//! app uses, and writes the decrypted Annex-B video to `$XVV_TEST_OUT`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use xvv_lib::net::stream_svc::{self, StreamConfig, StreamEvent};
use xvv_lib::protocol::login;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires a camera on the LAN"]
async fn live_stream_decrypts() {
    let ip = std::env::var("XVV_TEST_IP").expect("XVV_TEST_IP");
    let dev_id: u32 = std::env::var("XVV_TEST_DEVID")
        .expect("XVV_TEST_DEVID")
        .parse()
        .expect("dev id");
    let user = std::env::var("XVV_TEST_USER").expect("XVV_TEST_USER");
    let password = std::env::var("XVV_TEST_PASSWORD").expect("XVV_TEST_PASSWORD");
    let out = std::env::var("XVV_TEST_OUT").unwrap_or_else(|_| "/tmp/xvv-live.bin".into());

    let session = login::login(
        ip.parse().expect("ip"),
        dev_id,
        &user,
        &password,
        Duration::from_secs(5),
    )
    .await
    .expect("login");
    assert!(session.result.ok, "login failed: {session:?}");

    let video = Arc::new(Mutex::new(Vec::<u8>::new()));
    let audio_len = Arc::new(Mutex::new(0usize));
    let started = Arc::new(Mutex::new(None));

    let sink_video = Arc::clone(&video);
    let sink_audio = Arc::clone(&audio_len);
    let sink_started = Arc::clone(&started);
    let sink: stream_svc::FrameSink = Arc::new(move |event| match event {
        StreamEvent::Started(info) => *sink_started.lock().unwrap() = Some(info),
        StreamEvent::Video(chunk) => sink_video.lock().unwrap().extend_from_slice(&chunk.data),
        StreamEvent::Audio(chunk) => *sink_audio.lock().unwrap() += chunk.data.len(),
        StreamEvent::Stopped | StreamEvent::Error(_) => {}
    });

    let handle = stream_svc::spawn(
        StreamConfig {
            ip: ip.parse().unwrap(),
            dev_id,
            handle: session.sid,
            stream: 0,
            audio: true,
        },
        sink,
    )
    .expect("spawn");

    tokio::time::sleep(Duration::from_secs(6)).await;
    let info = handle.info();
    handle.stop();

    let data = video.lock().unwrap().clone();
    std::fs::write(&out, &data).expect("write");
    eprintln!(
        "started={:?} video_bytes={} audio_bytes={} -> {}",
        started.lock().unwrap(),
        data.len(),
        audio_len.lock().unwrap(),
        out
    );

    assert!(info.width > 0 && info.height > 0, "no resolution announced");
    // A dark scene compresses to a few hundred bytes per frame, so the byte
    // count is not a good health signal; require enough for a few frames.
    assert!(data.len() > 2_000, "too little video decrypted");
    // Decrypted HEVC/H.264 must contain an Annex-B start code.
    assert!(
        data.windows(4).any(|w| w == [0, 0, 0, 1]) || data.windows(3).any(|w| w == [0, 0, 1]),
        "no Annex-B start code; decryption likely wrong"
    );
}
