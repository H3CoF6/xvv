//! LAN control channel (cmd 170 PTZ / 195 zoom / 196 light / 197 night vision).
//!
//! Reverse-engineered from `HSLiveDataV2Transmitter::actionCtrlThreadFunc`. The
//! control thread does not open its own socket: it writes 16-byte fixed frames
//! with `sendto(fd, buf, 16, 0, NULL, 0)` on the *same* connected TCP socket
//! that carries PLAY and the media stream (the fd is stored at `this+796` by
//! `getDataFromDevice`). Frames are therefore interleaved into the live stream
//! and only exist while a stream is running.
//!
//! All fields are little-endian.
//!
//! cmd 170 - PTZ nudge:
//! ```text
//! [0:4]   u32 = 170
//! [4:6]   u16 = 1000   (ptzAutoV, constant in the vendor library)
//! [6:8]   u16 = 1000   (ptzAutoH, constant)
//! [8:10]  u16          left  = 1001 / right = 1002 / none = 1000
//! [10:12] u16          up    = 1003 / down  = 1004 / none = 1000
//! [12:14] u16          channel
//! [14:16] u16          step
//! ```
//! Both directions on one axis cancel out to 1000 (the vendor app clears the
//! pair), and the app repeats the frame every 100 ms while a button is held -
//! one frame is a small nudge, not a continuous move.
//!
//! cmd 195 - zoom:
//! ```text
//! [0:4]   u32 = 195
//! [4:8]   u32 action   1000 zoom in / 1001 zoom out / 1100 stop / 1101 absolute
//! [8:12]  u32 value    step for 1000/1001, target for 1101
//! ```
//!
//! cmd 196 - light:
//! ```text
//! [0:4]   u32 = 196
//! [4:8]   u32 action   1001 on / 1002 off / 1003 auto
//! [8]     u8  intensity
//! [9]     u8  save parameters to flash
//! ```
//!
//! cmd 197 - night vision + star light:
//! ```text
//! [0:4]   u32 = 197
//! [4:8]   u32 night action  1001 on / 1002 off / 1003 auto
//! [8]     u8  save parameters
//! [9:13]  u32 star light action  1001 on / 1002 off / 1003 auto
//! ```
//! The star-light field really is unaligned at `[9:13]`; it is copied from a
//! `u32` at `this+109` in the vendor library.

/// Total control frame length; every command is exactly this long.
pub const CONTROL_LEN: usize = 16;

pub const PTZ_CMD: u32 = 170;
pub const ZOOM_CMD: u32 = 195;
pub const LIGHT_CMD: u32 = 196;
pub const NIGHT_VISION_CMD: u32 = 197;

/// Constant written at `[4:6]` and `[6:8]` of the PTZ frame.
pub const PTZ_AUTO: u16 = 1000;

pub const PTZ_NONE: u16 = 1000;
pub const PTZ_LEFT: u16 = 1001;
pub const PTZ_RIGHT: u16 = 1002;
pub const PTZ_UP: u16 = 1003;
pub const PTZ_DOWN: u16 = 1004;

pub const ZOOM_IN: u32 = 1000;
pub const ZOOM_OUT: u32 = 1001;
pub const ZOOM_STOP: u32 = 1100;
/// Set the zoom level to an absolute `value` (0-100 in the vendor app).
pub const ZOOM_ABSOLUTE: u32 = 1101;

pub const LIGHT_ON: u32 = 1001;
pub const LIGHT_OFF: u32 = 1002;
pub const LIGHT_AUTO: u32 = 1003;

/// Which PTZ directions the user is holding. Opposing directions cancel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PtzDir {
    pub left: bool,
    pub right: bool,
    pub up: bool,
    pub down: bool,
}

impl PtzDir {
    /// A frame with every direction released, used to end a move.
    pub const STOP: PtzDir = PtzDir {
        left: false,
        right: false,
        up: false,
        down: false,
    };

    pub fn is_stop(&self) -> bool {
        *self == PtzDir::STOP
    }

    fn horizontal(self) -> u16 {
        match (self.left, self.right) {
            (true, false) => PTZ_LEFT,
            (false, true) => PTZ_RIGHT,
            _ => PTZ_NONE,
        }
    }

    fn vertical(self) -> u16 {
        match (self.up, self.down) {
            (true, false) => PTZ_UP,
            (false, true) => PTZ_DOWN,
            _ => PTZ_NONE,
        }
    }
}

/// Build a cmd 170 PTZ frame.
pub fn build_ptz(dir: PtzDir, channel: u16, step: u16) -> [u8; CONTROL_LEN] {
    let mut buf = [0u8; CONTROL_LEN];
    buf[0..4].copy_from_slice(&PTZ_CMD.to_le_bytes());
    buf[4..6].copy_from_slice(&PTZ_AUTO.to_le_bytes());
    buf[6..8].copy_from_slice(&PTZ_AUTO.to_le_bytes());
    buf[8..10].copy_from_slice(&dir.horizontal().to_le_bytes());
    buf[10..12].copy_from_slice(&dir.vertical().to_le_bytes());
    buf[12..14].copy_from_slice(&channel.to_le_bytes());
    buf[14..16].copy_from_slice(&step.to_le_bytes());
    buf
}

/// Build a cmd 195 zoom frame.
pub fn build_zoom(action: u32, value: u32) -> [u8; CONTROL_LEN] {
    let mut buf = [0u8; CONTROL_LEN];
    buf[0..4].copy_from_slice(&ZOOM_CMD.to_le_bytes());
    buf[4..8].copy_from_slice(&action.to_le_bytes());
    buf[8..12].copy_from_slice(&value.to_le_bytes());
    buf
}

/// Build a cmd 196 light frame.
pub fn build_light(action: u32, intensity: u8, save: bool) -> [u8; CONTROL_LEN] {
    let mut buf = [0u8; CONTROL_LEN];
    buf[0..4].copy_from_slice(&LIGHT_CMD.to_le_bytes());
    buf[4..8].copy_from_slice(&action.to_le_bytes());
    buf[8] = intensity;
    buf[9] = u8::from(save);
    buf
}

/// Build a cmd 197 night-vision / star-light frame.
pub fn build_night_vision(action: u32, star: u32, save: bool) -> [u8; CONTROL_LEN] {
    let mut buf = [0u8; CONTROL_LEN];
    buf[0..4].copy_from_slice(&NIGHT_VISION_CMD.to_le_bytes());
    buf[4..8].copy_from_slice(&action.to_le_bytes());
    buf[8] = u8::from(save);
    buf[9..13].copy_from_slice(&star.to_le_bytes());
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ptz_frame_layout() {
        let frame = build_ptz(
            PtzDir {
                left: true,
                ..PtzDir::STOP
            },
            0,
            5,
        );
        assert_eq!(frame.len(), 16);
        assert_eq!(u32::from_le_bytes(frame[0..4].try_into().unwrap()), 170);
        assert_eq!(u16::from_le_bytes(frame[4..6].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(frame[6..8].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(frame[8..10].try_into().unwrap()), 1001);
        assert_eq!(u16::from_le_bytes(frame[10..12].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(frame[12..14].try_into().unwrap()), 0);
        assert_eq!(u16::from_le_bytes(frame[14..16].try_into().unwrap()), 5);
    }

    #[test]
    fn ptz_direction_codes_match_the_vendor_thread() {
        let left = build_ptz(PtzDir { left: true, ..PtzDir::STOP }, 0, 0);
        let right = build_ptz(PtzDir { right: true, ..PtzDir::STOP }, 0, 0);
        let up = build_ptz(PtzDir { up: true, ..PtzDir::STOP }, 0, 0);
        let down = build_ptz(PtzDir { down: true, ..PtzDir::STOP }, 0, 0);
        // Horizontal uses 1001/1002, vertical uses 1003/1004.
        assert_eq!(u16::from_le_bytes(left[8..10].try_into().unwrap()), 1001);
        assert_eq!(u16::from_le_bytes(right[8..10].try_into().unwrap()), 1002);
        assert_eq!(u16::from_le_bytes(up[10..12].try_into().unwrap()), 1003);
        assert_eq!(u16::from_le_bytes(down[10..12].try_into().unwrap()), 1004);
    }

    #[test]
    fn opposing_directions_cancel() {
        let frame = build_ptz(
            PtzDir {
                left: true,
                right: true,
                up: true,
                down: true,
            },
            0,
            0,
        );
        assert_eq!(u16::from_le_bytes(frame[8..10].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(frame[10..12].try_into().unwrap()), 1000);
    }

    #[test]
    fn ptz_stop_frame_is_all_zero_directions() {
        let frame = build_ptz(PtzDir::STOP, 3, 0);
        assert!(PtzDir::STOP.is_stop());
        assert_eq!(u16::from_le_bytes(frame[8..10].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(frame[10..12].try_into().unwrap()), 1000);
        assert_eq!(u16::from_le_bytes(frame[12..14].try_into().unwrap()), 3);
    }

    #[test]
    fn zoom_frame_layout() {
        let frame = build_zoom(ZOOM_IN, 1);
        assert_eq!(u32::from_le_bytes(frame[0..4].try_into().unwrap()), 195);
        assert_eq!(u32::from_le_bytes(frame[4..8].try_into().unwrap()), 1000);
        assert_eq!(u32::from_le_bytes(frame[8..12].try_into().unwrap()), 1);
        assert!(frame[12..].iter().all(|&b| b == 0));

        let stop = build_zoom(ZOOM_STOP, 0);
        assert_eq!(u32::from_le_bytes(stop[4..8].try_into().unwrap()), 1100);
    }

    #[test]
    fn light_frame_layout() {
        let frame = build_light(LIGHT_ON, 3, true);
        assert_eq!(u32::from_le_bytes(frame[0..4].try_into().unwrap()), 196);
        assert_eq!(u32::from_le_bytes(frame[4..8].try_into().unwrap()), 1001);
        assert_eq!(frame[8], 3);
        assert_eq!(frame[9], 1);
        assert!(frame[10..].iter().all(|&b| b == 0));
    }

    #[test]
    fn night_vision_star_light_is_unaligned_at_nine() {
        let frame = build_night_vision(LIGHT_AUTO, LIGHT_ON, false);
        assert_eq!(u32::from_le_bytes(frame[0..4].try_into().unwrap()), 197);
        assert_eq!(u32::from_le_bytes(frame[4..8].try_into().unwrap()), 1003);
        assert_eq!(frame[8], 0);
        assert_eq!(u32::from_le_bytes(frame[9..13].try_into().unwrap()), 1001);
        assert!(frame[13..].iter().all(|&b| b == 0));
    }
}
