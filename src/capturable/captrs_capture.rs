use crate::capturable::{Capturable, Recorder};
use captrs::Capturer;
use std::boxed::Box;
use std::error::Error;
use winapi::shared::windef::{POINT, RECT};
use winapi::um::winuser::{GetCursorInfo, GetPhysicalCursorPos, CURSORINFO, CURSOR_SHOWING};

use super::Geometry;

#[derive(Clone)]
pub struct CaptrsCapturable {
    id: u8,
    name: String,
    screen: RECT,
    virtual_screen: RECT,
}

impl CaptrsCapturable {
    pub fn new(id: u8, name: String, screen: RECT, virtual_screen: RECT) -> CaptrsCapturable {
        CaptrsCapturable {
            id,
            name,
            screen,
            virtual_screen,
        }
    }
}

impl Capturable for CaptrsCapturable {
    fn name(&self) -> String {
        format!("Desktop {} (captrs)", self.name).into()
    }
    fn before_input(&mut self) -> Result<(), Box<dyn Error>> {
        Ok(())
    }
    fn recorder(&self, capture_cursor: bool) -> Result<Box<dyn Recorder>, Box<dyn Error>> {
        Ok(Box::new(CaptrsRecorder::new(self.id, self.screen, capture_cursor)?))
    }
    fn geometry(&self) -> Result<Geometry, Box<dyn Error>> {
        Ok(Geometry::VirtualScreen(
            self.screen.left - self.virtual_screen.left,
            self.screen.top - self.virtual_screen.top,
            (self.screen.right - self.screen.left) as u32,
            (self.screen.bottom - self.screen.top) as u32,
            self.screen.left,
            self.screen.top,
        ))
    }
}
#[derive(Debug)]
pub struct CaptrsError(String);

impl std::fmt::Display for CaptrsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(s) = self;
        write!(f, "{}", s)
    }
}

impl Error for CaptrsError {}
pub struct CaptrsRecorder {
    capturer: Capturer,
    screen: RECT,
    capture_cursor: bool,
    frame: Vec<captrs::Bgr8>,
}

// A fixed, high-contrast arrow, with its hot spot at (0, 0).
// '.' = transparent, '#' = black outline, 'o' = white interior.
const CURSOR: &[&[u8]] = &[
    b"#............",
    b"##...........",
    b"#o#..........",
    b"#oo#.........",
    b"#ooo#........",
    b"#oooo#.......",
    b"#ooooo#......",
    b"#oooooo#.....",
    b"#ooooooo#....",
    b"#oooooooo#...",
    b"#ooooooooo#..",
    b"#ooooo####...",
    b"#oo#oo#......",
    b"#o#.#oo#.....",
    b"##..#oo#.....",
    b"#....#oo#....",
    b".....#oo#....",
    b"......##.....",
];

fn cursor_position(screen: RECT) -> Option<(i64, i64)> {
    unsafe {
        let mut info: CURSORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<CURSORINFO>() as u32;
        if GetCursorInfo(&mut info) == 0 || info.flags & CURSOR_SHOWING == 0 {
            return None;
        }
        // DXGI desktop coordinates are in physical screen pixels.
        let mut pos: POINT = std::mem::zeroed();
        if GetPhysicalCursorPos(&mut pos) == 0 {
            return None;
        }
        Some((
            i64::from(pos.x) - i64::from(screen.left),
            i64::from(pos.y) - i64::from(screen.top),
        ))
    }
}

fn draw_cursor(frame: &mut [u8], w: usize, h: usize, x: i64, y: i64) {
    for (dy, row) in CURSOR.iter().enumerate() {
        let py = y + dy as i64;
        if py < 0 || py >= h as i64 {
            continue;
        }
        for (dx, &pixel) in row.iter().enumerate() {
            let px = x + dx as i64;
            if pixel == b'.' || px < 0 || px >= w as i64 {
                continue;
            }
            let offset = (py as usize * w + px as usize) * 4;
            let color = if pixel == b'#' { 0 } else { 255 };
            frame[offset..offset + 3].fill(color);
        }
    }
}

impl CaptrsRecorder {
    pub fn new(id: u8, screen: RECT, capture_cursor: bool) -> Result<CaptrsRecorder, Box<dyn Error>> {
        Ok(CaptrsRecorder {
            capturer: Capturer::new(id.into())?,
            screen,
            capture_cursor,
            frame: Vec::new(),
        })
    }
}

impl Recorder for CaptrsRecorder {
    fn capture(&mut self) -> Result<crate::video::PixelProvider<'_>, Box<dyn Error>> {
        // Own the captured frame so the cursor can be drawn in-place without
        // an additional full-frame copy. captrs already returns an owned Vec
        // on Windows.
        self.frame = self.capturer
            .capture_frame()
            .map_err(|_e| CaptrsError("Captrs failed to capture frame".into()))?;
        let (w, h) = self.capturer.geometry();
        let (w, h) = (w as usize, h as usize);
        let expected = w.checked_mul(h).and_then(|n| n.checked_mul(4))
            .ok_or_else(|| CaptrsError("Invalid frame dimensions".into()))?;
        if w == 0 || h == 0 || std::mem::size_of::<captrs::Bgr8>() != 4
            || self.frame.len() < expected / 4 {
            return Err(Box::new(CaptrsError("Invalid capture buffer".into())));
        }
        let position = if self.capture_cursor { cursor_position(self.screen) } else { None };
        // captrs on Windows returns BGRA8 pixels (four initialized u8s).
        // Limit the byte slice to the same tightly packed frame size used by
        // Weylus's original BGR0 encoder path.
        let frame = unsafe {
            std::slice::from_raw_parts_mut(self.frame.as_mut_ptr().cast::<u8>(), expected)
        };
        if let Some((x, y)) = position {
            draw_cursor(frame, w, h, x, y);
        }
        Ok(crate::video::PixelProvider::BGR0(w, h, frame))
    }
}

#[cfg(test)]
mod tests {
    use super::draw_cursor;

    #[test]
    fn cursor_is_clipped_at_frame_edges() {
        let mut frame = vec![127; 4 * 4 * 4];
        draw_cursor(&mut frame, 4, 4, 3, 3);
        assert_eq!(&frame[60..64], &[0, 0, 0, 127]);
        assert!(frame[..60].iter().all(|&v| v == 127));
        draw_cursor(&mut frame, 4, 4, -2, -2);
        assert_eq!(&frame[0..4], &[0, 0, 0, 127]);
        let before = frame.clone();
        draw_cursor(&mut frame, 4, 4, 10, 10);
        assert_eq!(frame, before);
    }
}
