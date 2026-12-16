//! A standalone PulseAudio can be suspended indefinitely by an idle WirePlumber
//! reservation. Ask for a handoff only on the card serving this WebView.
use std::{fs, process::Command};

fn query(args: &[&str]) -> Option<String> {
    let out = Command::new("timeout")
        .arg("1s")
        .args(args)
        .env("LC_ALL", "C")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn field<'a>(entry: &'a str, key: &str) -> Option<&'a str> {
    entry.lines().find_map(|line| line.trim().strip_prefix(key))
}

// pacmd exposes the suspend cause, which pactl's JSON output omits.
fn blocked_card(inputs: &str, sinks: &str, owns: impl Fn(u32) -> bool) -> Option<u32> {
    let sink = inputs.split("index: ").skip(1).find_map(|input| {
        if field(input, "state: ")? != "RUNNING"
            || field(input, "media.role = ")? != "\"webaudio\""
            || field(input, "application.process.binary = ")? != "\"WebKitWebProcess\""
            || !owns(
                field(input, "application.process.id = ")?
                    .trim_matches('"')
                    .parse()
                    .ok()?,
            )
        {
            return None;
        }
        field(input, "sink: ")?.split_whitespace().next()
    })?;
    let output = sinks
        .split("index: ")
        .skip(1)
        .find(|s| s.lines().next() == Some(sink))?;
    if field(output, "state: ")? != "SUSPENDED"
        || field(output, "suspend cause: ")? != "APPLICATION"
        || field(output, "muted: ")? != "no"
    {
        return None;
    }
    field(output, "alsa.card = ")?
        .trim_matches('"')
        .parse()
        .ok()
}

// Don't displace a PipeWire recording or playback stream. Require positive
// evidence that every hardware PCM substream on this card is closed.
fn idle(card: u32) -> Option<bool> {
    let mut found = false;
    for pcm in fs::read_dir(format!("/proc/asound/card{card}")).ok()? {
        let pcm = pcm.ok()?;
        if !pcm.file_name().to_str()?.starts_with("pcm") {
            continue;
        }
        for sub in fs::read_dir(pcm.path()).ok()? {
            let sub = sub.ok()?;
            if sub.file_name().to_str()?.starts_with("sub") {
                if fs::read_to_string(sub.path().join("status")).ok()?.trim() != "closed" {
                    return Some(false);
                }
                found = true;
            }
        }
    }
    Some(found)
}

pub(crate) fn recover() -> Option<()> {
    let parent = std::process::id().to_string();
    let card = blocked_card(
        &query(&["pacmd", "list-sink-inputs"])?,
        &query(&["pacmd", "list-sinks"])?,
        |pid| {
            fs::read_to_string(format!("/proc/{pid}/status"))
                .is_ok_and(|status| field(&status, "PPid:\t") == Some(parent.as_str()))
        },
    )?;
    let iface = "org.freedesktop.ReserveDevice1";
    let name = format!("{iface}.Audio{card}");
    let path = format!("/org/freedesktop/ReserveDevice1/Audio{card}");
    let owner = query(&[
        "busctl",
        "--user",
        "get-property",
        &name,
        &path,
        iface,
        "ApplicationName",
    ])?;
    if owner != "s \"WirePlumber\"" || !idle(card)? {
        return None;
    }
    let accepted = query(&[
        "busctl",
        "--user",
        "call",
        &name,
        &path,
        iface,
        "RequestRelease",
        "i",
        "0",
    ])?;
    (accepted == "b true").then_some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const INPUT: &str = "    index: 7\n\tstate: RUNNING\n\tsink: 2 <speaker>\n\t\tmedia.role = \"webaudio\"\n\t\tapplication.process.binary = \"WebKitWebProcess\"\n\t\tapplication.process.id = \"42\"\n";
    const SINKS: &str = "  * index: 0\n\tstate: SUSPENDED\n\tsuspend cause: APPLICATION\n\tmuted: no\n\talsa.card = \"1\"\n    index: 2\n\tstate: SUSPENDED\n\tsuspend cause: APPLICATION\n\tmuted: no\n\talsa.card = \"5\"\n";

    #[test]
    fn follows_the_webview_to_its_actual_card() {
        assert_eq!(blocked_card(INPUT, SINKS, |pid| pid == 42), Some(5));
        assert_eq!(blocked_card(INPUT, SINKS, |pid| pid == 11), None);
    }

    #[test]
    fn ignores_normal_idle_user_suspension_and_mute() {
        for cause in ["IDLE", "APPLICATION|USER", "USER"] {
            assert_eq!(
                blocked_card(INPUT, &SINKS.replace("APPLICATION", cause), |_| true),
                None
            );
        }
        assert_eq!(
            blocked_card(INPUT, &SINKS.replace("muted: no", "muted: yes"), |_| true),
            None
        );
        assert_eq!(
            blocked_card(&INPUT.replace("RUNNING", "CORKED"), SINKS, |_| true),
            None
        );
    }
}
