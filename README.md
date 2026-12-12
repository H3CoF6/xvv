# xvv

A Tauri 2 toolkit for **Macrovideo / V380** cameras on the local network.

This is the **backend** phase: device discovery and login. The frontend is a
deliberate placeholder.

## What works

| Feature | Status |
|---|---|
| LAN discovery (UDP broadcast poll, pushes events) | ✅ verified on real hardware |
| Login (fetch `sid` / `token` / domain) | ✅ verified on real hardware |
| Credential persistence (cross-platform JSON store) | ✅ |
| Video stream / PLAY | ⏳ next phase |

## Protocol (reverse-engineered, verified)

### Discovery

Broadcast ASCII `NVDEVSEARCH^100` to `:10008`; cameras answer on `:10009` with

```
NVDEVRESULT^200^<mac>^<ip>^<mask>^<gw>^5040^5050^5051^<port>^7050^5040^<devid>^0^1
```

No credentials are needed, so the device id is known **before** connecting.

### Login (TCP `:8800`)

256-byte frame; password is `AES-128-ECB(PKCS5(AES-128-ECB(PKCS5(pwd), "macrovideo+*#!^@")), randomKey)`.
Passwords longer than 28 bytes are transformed to `base64(lowercase_hex(md5(pwd)))` first.

Response codes: `1001` ok, `1011` no such user, `1012` wrong password,
`1018` device-id mismatch.

## Virtual adapters

Discovery only broadcasts on physical interfaces. Clash TUN, Tailscale
(`100.64.0.0/10`), Docker bridges, libvirt and veth adapters are filtered by
name and address range, so traffic never leaks into fake-ip or container
networks.

## Build & run

```bash
# headless tools (no GUI needed)
cargo run --bin xvv-cli -- discover 6
cargo run --bin xvv-cli -- login 192.168.1.103 62017641 <user> <password>

# quality gate
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test -p xvv

# GUI (requires `cargo install tauri-cli`)
cargo tauri dev
```

## Tauri commands

| Command | Purpose |
|---|---|
| `start_discovery` / `stop_discovery` | control the background poller |
| `list_devices` | snapshot of the device table |
| `login` | perform the handshake |
| `save_credential` / `load_credential` / `list_credentials` / `delete_credential` | store |

Events: `discovery://changed` (coalesced delta), `discovery://error`.
