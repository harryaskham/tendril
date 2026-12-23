//! The person at an X11 desktop: when they last touched a key or the mouse, and the red edge they
//! see while an agent acts.

use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ab_glyph::{Font, FontRef, Glyph, PxScale, ScaleFont, point};
use x11rb::COPY_DEPTH_FROM_PARENT;
use x11rb::connection::Connection;
use x11rb::image::{BitsPerPixel, Image, ImageOrder, ScanlinePad};
use x11rb::protocol::shape::{ConnectionExt as _, SK, SO};
use x11rb::protocol::sync::ConnectionExt as _;
use x11rb::protocol::xinput::{ConnectionExt as _, Device, DeviceType};
use x11rb::protocol::xproto::{
    AtomEnum, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux,
    EventMask, Gcontext, PropMode, Rectangle, StackMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::model::Bounds;
use crate::person::{Edge, EdgeRequest, Touches};
use crate::platform::CaptureTargetKind;

/// The class of the edge's window, so that Tendril leaves it out of its lists.
pub(crate) const EDGE_CLASS: &str = "tendril-edge";

const RED: [u8; 3] = [214, 40, 40];
const WHITE: [u8; 3] = [255, 255, 255];
const LABEL_FONT: &[u8] = include_bytes!("../assets/edge-label.ttf");

/// Idle clocks of the real keys and mice. Tendril types through the server's XTEST devices, which
/// have clocks of their own.
pub(crate) struct X11Touches {
    connection: RustConnection,
    clocks: Vec<u32>,
}

impl X11Touches {
    pub(crate) fn connect(display: Option<&str>) -> Option<Self> {
        let (connection, _) = x11rb::connect(display).ok()?;
        connection
            .xinput_xi_query_version(2, 2)
            .ok()?
            .reply()
            .ok()?;
        connection.sync_initialize(3, 1).ok()?.reply().ok()?;
        let devices = connection
            .xinput_xi_query_device(Device::ALL)
            .ok()?
            .reply()
            .ok()?
            .infos
            .into_iter()
            .filter(|device| {
                matches!(
                    device.type_,
                    DeviceType::SLAVE_KEYBOARD
                        | DeviceType::SLAVE_POINTER
                        | DeviceType::FLOATING_SLAVE
                ) && !String::from_utf8_lossy(&device.name).contains("XTEST")
            })
            .map(|device| format!("DEVICEIDLETIME {}", device.deviceid))
            .collect::<Vec<_>>();
        let clocks = connection
            .sync_list_system_counters()
            .ok()?
            .reply()
            .ok()?
            .counters
            .into_iter()
            .filter(|counter| {
                devices
                    .iter()
                    .any(|device| device.as_bytes() == counter.name.as_slice())
            })
            .map(|counter| counter.counter)
            .collect::<Vec<_>>();
        (!clocks.is_empty()).then_some(Self { connection, clocks })
    }
}

impl Touches for X11Touches {
    fn last(&self) -> Option<Instant> {
        let idle = self
            .clocks
            .iter()
            .filter_map(|clock| {
                let value = self
                    .connection
                    .sync_query_counter(*clock)
                    .ok()?
                    .reply()
                    .ok()?
                    .counter_value;
                Some((u64::try_from(value.hi).ok()? << 32) | u64::from(value.lo))
            })
            .min()?;
        Instant::now().checked_sub(Duration::from_millis(idle))
    }
}

pub(crate) struct X11Edge {
    says: Option<Sender<String>>,
    drawing: Option<JoinHandle<()>>,
    in_the_way: bool,
}

impl X11Edge {
    pub(crate) fn show(
        display: Option<&str>,
        request: &EdgeRequest<'_>,
        label: &str,
    ) -> Option<Self> {
        let (connection, screen_number) = x11rb::connect(display).ok()?;
        let screen = connection.setup().roots.get(screen_number)?.clone();
        connection.shape_query_version().ok()?.reply().ok()?;
        let size = (screen.width_in_pixels, screen.height_in_pixels);
        let window = request.target_id.strip_prefix("0x").and_then(|id| {
            (request.kind == CaptureTargetKind::Window)
                .then(|| u32::from_str_radix(id, 16).ok())
                .flatten()
        });
        let around = window.map_or_else(
            || request.bounds.clone(),
            |window| with_title_bar(&connection, window, request.bounds),
        );
        let scale = (f32::from(size.1) / 1080.0).clamp(1.0, 3.0);
        let plan = Plan::new(&around, size, scale);
        let in_the_way = request.kind == CaptureTargetKind::Display || plan.covers(request.bounds);
        let mut drawing = Drawing::new(connection, screen.root, plan, scale)?;
        drawing.label(label);

        let (says, hears) = mpsc::channel::<String>();
        let thread = std::thread::spawn(move || {
            loop {
                match hears.recv_timeout(Duration::from_millis(100)) {
                    Ok(label) => drawing.label(&label),
                    // Stay above windows that were raised since.
                    Err(RecvTimeoutError::Timeout) => drawing.raise(),
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
            drawing.remove();
        });
        Some(Self {
            says: Some(says),
            drawing: Some(thread),
            in_the_way,
        })
    }
}

impl Edge for X11Edge {
    fn say(&self, what: &str) {
        if let Some(says) = &self.says {
            let _ = says.send(what.to_owned());
        }
    }

    fn is_in_the_way(&self) -> bool {
        self.in_the_way
    }
}

impl Drop for X11Edge {
    fn drop(&mut self) {
        self.says.take();
        if let Some(drawing) = self.drawing.take() {
            let _ = drawing.join();
        }
        if self.in_the_way {
            // The program has to paint again what the edge covered.
            std::thread::sleep(Duration::from_millis(80));
        }
    }
}

/// The window with its title bar and border, as the window manager drew them.
fn with_title_bar(connection: &RustConnection, window: Window, bounds: &Bounds) -> Bounds {
    let extents = connection
        .intern_atom(true, b"_NET_FRAME_EXTENTS")
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|atom| {
            connection
                .get_property(false, window, atom.atom, AtomEnum::CARDINAL, 0, 4)
                .ok()
        })
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|reply| Some(reply.value32()?.collect::<Vec<_>>()));
    let Some([left, right, top, bottom]) = extents.as_deref() else {
        return bounds.clone();
    };
    let near = |place: i32, by: u32| place.saturating_sub(i32::try_from(by).unwrap_or(0));
    Bounds {
        x: near(bounds.x, *left),
        y: near(bounds.y, *top),
        width: bounds.width.saturating_add(left + right),
        height: bounds.height.saturating_add(top + bottom),
    }
}

/// Where the edge and its label go on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    /// The outside of the edge.
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    line: i32,
    label_top: i32,
    label_height: i32,
    /// The widest the label may be.
    label_width: i32,
}

impl Plan {
    fn new(around: &Bounds, screen: (u16, u16), scale: f32) -> Self {
        let line = whole(4.0 * scale);
        let label_height = whole(26.0 * scale);
        let (width, height) = (i32::from(screen.0), i32::from(screen.1));
        let far =
            |place: i32, size: u32| place.saturating_add(i32::try_from(size).unwrap_or(i32::MAX));
        // A window without room round it gets the edge on its inside.
        let left = (around.x - line).clamp(0, width - 1);
        let top = (around.y - line).clamp(0, height - 1);
        let right = (far(around.x, around.width) + line).clamp(left + 1, width);
        let bottom = (far(around.y, around.height) + line).clamp(top + 1, height);
        let label_top = if bottom + label_height <= height {
            bottom
        } else if top >= label_height {
            top - label_height
        } else {
            bottom - line - label_height
        };
        Self {
            left,
            top,
            right,
            bottom,
            line,
            label_top,
            label_height,
            label_width: right - left - 2 * line,
        }
    }

    fn origin(&self) -> (i32, i32) {
        (self.left, self.top.min(self.label_top))
    }

    fn size(&self) -> (i32, i32) {
        let (_, top) = self.origin();
        (
            self.right - self.left,
            self.bottom.max(self.label_top + self.label_height) - top,
        )
    }

    /// The four sides, then the label, in the coordinates of the edge's own window.
    fn parts(&self, label_width: i32) -> [Rectangle; 5] {
        let (left, top) = self.origin();
        let part = |x0: i32, y0: i32, x1: i32, y1: i32| Rectangle {
            x: i16::try_from(x0 - left).unwrap_or(i16::MAX),
            y: i16::try_from(y0 - top).unwrap_or(i16::MAX),
            width: u16::try_from(x1 - x0).unwrap_or(0),
            height: u16::try_from(y1 - y0).unwrap_or(0),
        };
        let label_left = self.left + self.line;
        [
            part(self.left, self.top, self.right, self.top + self.line),
            part(self.left, self.bottom - self.line, self.right, self.bottom),
            part(self.left, self.top, self.left + self.line, self.bottom),
            part(self.right - self.line, self.top, self.right, self.bottom),
            part(
                label_left,
                self.label_top,
                label_left + label_width.min(self.label_width),
                self.label_top + self.label_height,
            ),
        ]
    }

    fn covers(&self, target: &Bounds) -> bool {
        let (left, top) = self.origin();
        self.parts(self.label_width).iter().any(|part| {
            let x = i64::from(left) + i64::from(part.x);
            let y = i64::from(top) + i64::from(part.y);
            x < i64::from(target.x) + i64::from(target.width)
                && x + i64::from(part.width) > i64::from(target.x)
                && y < i64::from(target.y) + i64::from(target.height)
                && y + i64::from(part.height) > i64::from(target.y)
        })
    }
}

#[allow(clippy::cast_possible_truncation)]
fn whole(value: f32) -> i32 {
    value.round() as i32
}

struct Drawing {
    connection: RustConnection,
    window: Window,
    ink: Gcontext,
    depth: u8,
    plan: Plan,
    scale: f32,
}

impl Drawing {
    fn new(connection: RustConnection, root: Window, plan: Plan, scale: f32) -> Option<Self> {
        let screen = connection
            .setup()
            .roots
            .iter()
            .find(|screen| screen.root == root)?;
        let depth = screen.root_depth;
        // The colours below are 8 bits each of red, green and blue.
        if !matches!(depth, 24 | 32) {
            return None;
        }
        let window = connection.generate_id().ok()?;
        let (x, y) = plan.origin();
        let (width, height) = plan.size();
        let red = u32::from_be_bytes([0, RED[0], RED[1], RED[2]]);
        connection
            .create_window(
                COPY_DEPTH_FROM_PARENT,
                window,
                root,
                i16::try_from(x).ok()?,
                i16::try_from(y).ok()?,
                u16::try_from(width).ok()?,
                u16::try_from(height).ok()?,
                0,
                WindowClass::INPUT_OUTPUT,
                0,
                &CreateWindowAux::new()
                    .override_redirect(1)
                    .background_pixel(red)
                    .event_mask(EventMask::NO_EVENT),
            )
            .ok()?;
        let class = format!("{EDGE_CLASS}\0{EDGE_CLASS}\0");
        connection
            .change_property8(
                PropMode::REPLACE,
                window,
                AtomEnum::WM_CLASS,
                AtomEnum::STRING,
                class.as_bytes(),
            )
            .ok()?;
        // Clicks go through to what is below.
        connection
            .shape_rectangles(
                SO::SET,
                SK::INPUT,
                ClipOrdering::UNSORTED,
                window,
                0,
                0,
                &[],
            )
            .ok()?;
        let ink = connection.generate_id().ok()?;
        connection
            .create_gc(ink, window, &CreateGCAux::new())
            .ok()?;
        Some(Self {
            connection,
            window,
            ink,
            depth,
            plan,
            scale,
        })
    }

    fn label(&mut self, text: &str) {
        let picture = LabelPicture::draw(
            text,
            self.scale,
            self.plan.label_width,
            self.plan.label_height,
        );
        let _ = self.show(&picture);
    }

    fn show(&self, picture: &LabelPicture) -> Option<()> {
        let parts = self.plan.parts(picture.width);
        self.connection
            .shape_rectangles(
                SO::SET,
                SK::BOUNDING,
                ClipOrdering::UNSORTED,
                self.window,
                0,
                0,
                &parts,
            )
            .ok()?;
        self.connection.map_window(self.window).ok()?;
        self.raise();
        let image = Image::new(
            u16::try_from(picture.width).ok()?,
            u16::try_from(self.plan.label_height).ok()?,
            ScanlinePad::Pad32,
            self.depth,
            BitsPerPixel::B32,
            ImageOrder::LsbFirst,
            picture.pixels.as_slice().into(),
        )
        .ok()?;
        image
            .native(self.connection.setup())
            .ok()?
            .put(
                &self.connection,
                self.window,
                self.ink,
                parts[4].x,
                parts[4].y,
            )
            .ok()?;
        self.connection.flush().ok()
    }

    fn raise(&self) {
        let _ = self.connection.configure_window(
            self.window,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        );
        let _ = self.connection.flush();
    }

    fn remove(&self) {
        let _ = self.connection.destroy_window(self.window);
        let _ = self.connection.sync();
    }
}

/// White words on red, four bytes a pixel: blue, green, red, nothing.
struct LabelPicture {
    width: i32,
    pixels: Vec<u8>,
}

impl LabelPicture {
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn draw(text: &str, scale: f32, most_width: i32, height: i32) -> Self {
        let margin = 10.0 * scale;
        let Ok(font) = FontRef::try_from_slice(LABEL_FONT) else {
            return Self::blank(1, height);
        };
        let size = PxScale::from(17.0 * scale);
        let scaled = font.as_scaled(size);
        let baseline = (height as f32 + scaled.ascent() + scaled.descent()) / 2.0;
        let mut glyphs: Vec<Glyph> = Vec::new();
        let mut x = margin;
        for character in text.chars() {
            let id = match font.glyph_id(character) {
                missing if missing.0 == 0 => font.glyph_id('?'),
                found => found,
            };
            if let Some(last) = glyphs.last() {
                x += scaled.kern(last.id, id);
            }
            glyphs.push(id.with_scale_and_position(size, point(x, baseline)));
            x += scaled.h_advance(id);
        }
        let width = ((x + margin).ceil() as i32).clamp(1, most_width.max(1));
        let mut picture = Self::blank(width, height);
        for outline in glyphs
            .into_iter()
            .filter_map(|glyph| font.outline_glyph(glyph))
        {
            let place = outline.px_bounds();
            outline.draw(|dx, dy, cover| {
                picture.mix(
                    (place.min.x + dx as f32) as i32,
                    (place.min.y + dy as f32) as i32,
                    height,
                    cover,
                );
            });
        }
        picture
    }

    fn blank(width: i32, height: i32) -> Self {
        let count = usize::try_from(width.saturating_mul(height)).unwrap_or(0);
        Self {
            width,
            pixels: [RED[2], RED[1], RED[0], 0].repeat(count),
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn mix(&mut self, x: i32, y: i32, height: i32, cover: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= height {
            return;
        }
        let Ok(at) = usize::try_from((y * self.width + x) * 4) else {
            return;
        };
        let cover = cover.clamp(0.0, 1.0);
        for (channel, colour) in [2, 1, 0].into_iter().enumerate() {
            let from = f32::from(RED[colour]);
            let to = f32::from(WHITE[colour]);
            self.pixels[at + channel] = (from + (to - from) * cover).round() as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{LabelPicture, Plan};
    use crate::model::Bounds;

    fn window(x: i32, y: i32, width: u32, height: u32) -> Bounds {
        Bounds {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn the_edge_goes_round_a_window_with_room() {
        let target = window(100, 100, 400, 300);
        let plan = Plan::new(&target, (1920, 1080), 1.0);
        assert_eq!((plan.left, plan.top), (96, 96));
        assert_eq!((plan.right, plan.bottom), (504, 404));
        assert_eq!(plan.label_top, 404);
        assert!(!plan.covers(&target));
    }

    #[test]
    fn a_window_at_the_bottom_has_its_label_above() {
        let target = window(100, 780, 400, 296);
        let plan = Plan::new(&target, (1920, 1080), 1.0);
        assert_eq!(plan.label_top, 776 - 26);
        assert!(!plan.covers(&target));
    }

    #[test]
    fn a_window_that_fills_the_screen_has_the_edge_inside() {
        let target = window(0, 0, 1920, 1080);
        let plan = Plan::new(&target, (1920, 1080), 1.0);
        assert_eq!((plan.left, plan.top), (0, 0));
        assert_eq!((plan.right, plan.bottom), (1920, 1080));
        assert!(plan.covers(&target));
    }

    #[test]
    fn a_label_is_as_wide_as_its_words_and_fits() {
        let short = LabelPicture::draw("claude is typing", 1.0, 400, 26);
        let long = LabelPicture::draw(&"claude is typing ".repeat(20), 1.0, 400, 26);
        assert!(short.width > 60 && short.width < 200, "{}", short.width);
        assert_eq!(long.width, 400);
        assert_eq!(long.pixels.len(), 400 * 26 * 4);
        assert!(
            short
                .pixels
                .chunks(4)
                .any(|pixel| pixel == [255, 255, 255, 0])
        );
    }
}
