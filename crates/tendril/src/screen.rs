//! What a run did to the screen.
//!
//! A run takes a picture, acts, waits until the screen stops changing, and compares the last
//! picture with the first. The caller gets the new picture with a red box round each difference,
//! or the plain fact that nothing changed.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use image::{Rgba, RgbaImage};

use crate::capture::{InputSpace, PictureLimits, encode_picture};
use crate::error::TendrilError;
use crate::model::{Bounds, OpenWindow, ScreenPicture, ScreenReport, TargetSelector};
use crate::platform::{CaptureRequest, CaptureTargetKind, PlatformAdapter, TargetDiscoveryRequest};

/// The longest a run waits for the screen to settle, unless it says otherwise.
pub(crate) const DEFAULT_SETTLE_MS: u64 = 2_500;

const LOOK_EVERY: Duration = Duration::from_millis(150);

/// The screen has settled when it has not changed for this long. A pressed button changes at once,
/// and what it brings comes later.
const QUIET: Duration = Duration::from_millis(600);

/// A colour channel has to move by more than this to count. macOS darkens a window's title by 13 a
/// while after the window came to the front, and nobody sees that.
const TOLERANCE: u8 = 16;

/// Differences are found in cells of this many pixels, then trimmed to the pixels that changed.
const CELL: usize = 8;

/// More boxes than this say less than fewer, larger ones.
const MAX_BOXES: usize = 12;

/// A blinking text cursor is at most this wide and high, on a 2x display.
const CARET: (u32, u32) = (4, 72);

const BOX_COLOUR: Rgba<u8> = Rgba([230, 30, 30, 255]);
const BOX_HALO: Rgba<u8> = Rgba([255, 255, 255, 255]);

/// The place a run looks at.
pub(crate) trait Eyes {
    fn look(&self) -> Result<RgbaImage, TendrilError>;

    /// What is on the desktop. `None` when that cannot be told.
    fn desktop(&self) -> Option<Desktop>;
}

pub(crate) struct Desktop {
    pub windows: Vec<OpenWindow>,
    /// The size of the target in the coordinates `run` uses. `None` when the target has gone.
    pub target_size: Option<(u32, u32)>,
}

/// A window or display, seen through its platform adapter.
pub(crate) struct AdapterEyes<'a> {
    pub adapter: &'a dyn PlatformAdapter,
    pub target: &'a TargetSelector,
    pub timeout_ms: Option<u64>,
}

impl AdapterEyes<'_> {
    fn kind(&self) -> CaptureTargetKind {
        match self.target {
            TargetSelector::Window { .. } => CaptureTargetKind::Window,
            TargetSelector::Display { .. } => CaptureTargetKind::Display,
        }
    }
}

impl Eyes for AdapterEyes<'_> {
    fn look(&self) -> Result<RgbaImage, TendrilError> {
        let artifact = self.adapter.capture(&CaptureRequest {
            target: self.kind(),
            target_id: self.target.id().to_owned(),
            timeout_ms: self.timeout_ms,
        })?;
        decode(&artifact.image_bytes)
    }

    fn desktop(&self) -> Option<Desktop> {
        let targets = self
            .adapter
            .discover_targets(&TargetDiscoveryRequest)
            .ok()?
            .targets;
        let target_size = targets
            .iter()
            .find(|target| target.kind == self.kind() && target.id == self.target.id())
            .map(|target| (target.bounds.width, target.bounds.height));
        let windows = targets
            .into_iter()
            .filter(|target| target.kind == CaptureTargetKind::Window)
            .map(|target| OpenWindow {
                id: target.id,
                title: target.title.unwrap_or(target.name),
            })
            .collect();
        Some(Desktop {
            windows,
            target_size,
        })
    }
}

pub(crate) fn decode(bytes: &[u8]) -> Result<RgbaImage, TendrilError> {
    image::load_from_memory(bytes)
        .map(|picture| picture.to_rgba8())
        .map_err(|error| {
            TendrilError::execution_failure(
                "capture_decode_failed",
                format!("captured image could not be decoded: {error}"),
                None,
            )
        })
}

/// Act, wait for the screen to settle, and say what is different.
///
/// Not being able to look never fails the run: the act has happened, and the report says why there
/// is no picture.
pub(crate) fn act_and_look<T>(
    eyes: &dyn Eyes,
    settle: Duration,
    limits: &PictureLimits,
    act: impl FnOnce() -> Result<T, TendrilError>,
) -> Result<(T, ScreenReport), TendrilError> {
    let desktop = eyes.desktop();
    let before = eyes.look();
    let outcome = act()?;
    let report = match before {
        Ok(before) => look_again(eyes, &before, desktop.as_ref(), settle, limits),
        Err(error) => unseen(&error),
    };
    Ok((outcome, report))
}

fn unseen(error: &TendrilError) -> ScreenReport {
    ScreenReport {
        summary: format!("Could not look at the screen: {error}"),
        changed: None,
        settled: false,
        waited_ms: 0,
        changes: Vec::new(),
        opened: Vec::new(),
        closed: Vec::new(),
        picture: None,
    }
}

fn look_again(
    eyes: &dyn Eyes,
    before: &RgbaImage,
    desktop_before: Option<&Desktop>,
    settle: Duration,
    limits: &PictureLimits,
) -> ScreenReport {
    let started = Instant::now();
    let watched = watch(eyes, started, settle);
    let waited_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let desktop_after = eyes.desktop();
    let (opened, closed) = match (desktop_before, &desktop_after) {
        (Some(before), Some(after)) => (
            missing_from(&after.windows, &before.windows),
            missing_from(&before.windows, &after.windows),
        ),
        _ => (Vec::new(), Vec::new()),
    };
    let gone = desktop_after
        .as_ref()
        .is_some_and(|desktop| desktop.target_size.is_none());
    let target_size = desktop_after.and_then(|desktop| desktop.target_size);

    let (after, settled) = match watched {
        Ok(watched) => watched,
        Err(_) if gone => {
            return ScreenReport {
                summary: sentence("The window closed.", true, waited_ms, &opened, &[]),
                changed: Some(true),
                settled: true,
                waited_ms,
                changes: Vec::new(),
                opened,
                closed,
                picture: None,
            };
        }
        Err(error) => return unseen(&error),
    };

    let resized = after.dimensions() != before.dimensions();
    let boxes = if resized {
        Vec::new()
    } else {
        changed_boxes(before, &after)
    };
    let what = match (resized, boxes.len()) {
        (true, _) => "The window changed size.".to_owned(),
        (false, 0) => "Nothing changed.".to_owned(),
        (false, 1) => "1 area changed.".to_owned(),
        (false, count) => format!("{count} areas changed."),
    };
    let space = InputSpace::new(after.dimensions(), target_size);
    let picture = picture_of(&after, &boxes, &space, limits);

    ScreenReport {
        summary: sentence(&what, settled, waited_ms, &opened, &closed),
        changed: Some(resized || !boxes.is_empty()),
        settled,
        waited_ms,
        changes: boxes.iter().map(|area| space.run_area(area)).collect(),
        opened,
        closed,
        picture,
    }
}

/// Look until the screen has been still for a while, or until time is up.
fn watch(
    eyes: &dyn Eyes,
    started: Instant,
    settle: Duration,
) -> Result<(RgbaImage, bool), TendrilError> {
    let mut last = eyes.look()?;
    let mut still_since = started;
    loop {
        let left = settle.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Ok((last, false));
        }
        std::thread::sleep(LOOK_EVERY.min(left));
        let next = eyes.look()?;
        if !same(&last, &next) {
            still_since = Instant::now();
        }
        last = next;
        if still_since.elapsed() >= QUIET {
            return Ok((last, true));
        }
    }
}

fn same(one: &RgbaImage, other: &RgbaImage) -> bool {
    one.dimensions() == other.dimensions() && changed_boxes(one, other).is_empty()
}

fn missing_from(these: &[OpenWindow], those: &[OpenWindow]) -> Vec<OpenWindow> {
    these
        .iter()
        .filter(|window| those.iter().all(|other| other.id != window.id))
        .cloned()
        .collect()
}

fn sentence(
    what: &str,
    settled: bool,
    waited_ms: u64,
    opened: &[OpenWindow],
    closed: &[OpenWindow],
) -> String {
    let mut text = what.to_owned();
    if !settled {
        let _ = write!(text, " Still changing after {waited_ms} ms.");
    }
    for (verb, windows) in [("Opened", opened), ("Closed", closed)] {
        for window in windows {
            let _ = write!(text, " {verb} window {} \"{}\".", window.id, window.title);
        }
    }
    text
}

/// The areas that differ between two pictures of the same size, in reading order.
///
/// Changes near each other share a box. A blinking text cursor is left out.
fn changed_boxes(before: &RgbaImage, after: &RgbaImage) -> Vec<Bounds> {
    let cells = changed_cells(before, after);
    let mut reach = 2;
    loop {
        let boxes = join_cells(&cells, reach)
            .into_iter()
            .map(|group| trim(before, after, &group))
            .filter(|area| area.width > CARET.0 || area.height > CARET.1)
            .collect::<Vec<_>>();
        if boxes.len() <= MAX_BOXES {
            return boxes;
        }
        reach *= 2;
    }
}

struct Cells {
    columns: usize,
    rows: usize,
    changed: Vec<bool>,
}

fn changed_cells(before: &RgbaImage, after: &RgbaImage) -> Cells {
    let width = before.width() as usize;
    let height = before.height() as usize;
    let columns = width.div_ceil(CELL);
    let rows = height.div_ceil(CELL);
    let mut changed = vec![false; columns * rows];
    let stride = width * 4;
    if stride > 0 {
        let lines = before
            .as_raw()
            .chunks_exact(stride)
            .zip(after.as_raw().chunks_exact(stride));
        for (y, (old, new)) in lines.enumerate() {
            if old == new {
                continue;
            }
            for (x, (old, new)) in old.chunks_exact(4).zip(new.chunks_exact(4)).enumerate() {
                if differs(old, new) {
                    changed[y / CELL * columns + x / CELL] = true;
                }
            }
        }
    }
    Cells {
        columns,
        rows,
        changed,
    }
}

fn differs(old: &[u8], new: &[u8]) -> bool {
    old.iter()
        .zip(new)
        .any(|(old, new)| old.abs_diff(*new) > TOLERANCE)
}

/// Group changed cells that are within `reach` cells of each other. Each group is its extent in
/// cells: left, top, right and bottom, inclusive.
fn join_cells(cells: &Cells, reach: usize) -> Vec<(usize, usize, usize, usize)> {
    let mut seen = vec![false; cells.changed.len()];
    let mut groups = Vec::new();
    for start in 0..cells.changed.len() {
        if !cells.changed[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        let mut queue = VecDeque::from([start]);
        let mut group = (usize::MAX, usize::MAX, 0, 0);
        while let Some(cell) = queue.pop_front() {
            let (x, y) = (cell % cells.columns, cell / cells.columns);
            group = (
                group.0.min(x),
                group.1.min(y),
                group.2.max(x),
                group.3.max(y),
            );
            for near_y in y.saturating_sub(reach)..=(y + reach).min(cells.rows - 1) {
                for near_x in x.saturating_sub(reach)..=(x + reach).min(cells.columns - 1) {
                    let near = near_y * cells.columns + near_x;
                    if cells.changed[near] && !seen[near] {
                        seen[near] = true;
                        queue.push_back(near);
                    }
                }
            }
        }
        groups.push(group);
    }
    groups
}

/// The smallest box round the pixels that changed inside a group of cells.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
fn trim(
    before: &RgbaImage,
    after: &RgbaImage,
    &(left, top, right, bottom): &(usize, usize, usize, usize),
) -> Bounds {
    let first_x = (left * CELL) as u32;
    let first_y = (top * CELL) as u32;
    let end_x = (((right + 1) * CELL) as u32).min(before.width());
    let end_y = (((bottom + 1) * CELL) as u32).min(before.height());
    let mut extent = (u32::MAX, u32::MAX, 0, 0);
    for y in first_y..end_y {
        for x in first_x..end_x {
            if differs(&before.get_pixel(x, y).0, &after.get_pixel(x, y).0) {
                extent = (
                    extent.0.min(x),
                    extent.1.min(y),
                    extent.2.max(x),
                    extent.3.max(y),
                );
            }
        }
    }
    Bounds {
        x: extent.0 as i32,
        y: extent.1 as i32,
        width: extent.2 - extent.0 + 1,
        height: extent.3 - extent.1 + 1,
    }
}

fn picture_of(
    after: &RgbaImage,
    boxes: &[Bounds],
    space: &InputSpace,
    limits: &PictureLimits,
) -> Option<ScreenPicture> {
    let mut scaled = limits.fit(after);
    let ratio_x = f64::from(scaled.width()) / f64::from(after.width().max(1));
    let ratio_y = f64::from(scaled.height()) / f64::from(after.height().max(1));
    for area in boxes {
        draw_box(&mut scaled, area, ratio_x, ratio_y);
    }
    let output_to_source = space.output_to_source(scaled.dimensions());
    let (width, height) = scaled.dimensions();
    let (media_type, image_base64) = encode_picture(scaled, limits).ok()?;
    Some(ScreenPicture {
        width,
        height,
        output_to_source,
        media_type,
        image_base64: Some(image_base64),
    })
}

/// A red outline just outside the change, with a white line round it so that it shows on red.
#[allow(clippy::cast_possible_truncation)]
fn draw_box(picture: &mut RgbaImage, area: &Bounds, ratio_x: f64, ratio_y: f64) {
    let left = (f64::from(area.x) * ratio_x).floor() as i64;
    let top = (f64::from(area.y) * ratio_y).floor() as i64;
    let right = ((f64::from(area.x) + f64::from(area.width)) * ratio_x).ceil() as i64;
    let bottom = ((f64::from(area.y) + f64::from(area.height)) * ratio_y).ceil() as i64;
    for (gap, colour) in [(5, BOX_HALO), (4, BOX_COLOUR), (3, BOX_COLOUR)] {
        outline(
            picture,
            (left - gap, top - gap, right + gap - 1, bottom + gap - 1),
            colour,
        );
    }
}

fn outline(
    picture: &mut RgbaImage,
    (left, top, right, bottom): (i64, i64, i64, i64),
    colour: Rgba<u8>,
) {
    let mut dot = |x: i64, y: i64| {
        if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
            && x < picture.width()
            && y < picture.height()
        {
            picture.put_pixel(x, y, colour);
        }
    };
    for x in left..=right {
        dot(x, top);
        dot(x, bottom);
    }
    for y in top..=bottom {
        dot(left, y);
        dot(right, y);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Duration;

    use base64::Engine as _;
    use image::{Rgba, RgbaImage};

    use super::{
        BOX_COLOUR, DEFAULT_SETTLE_MS, Desktop, Eyes, act_and_look, changed_boxes, decode,
    };
    use crate::capture::PictureLimits;
    use crate::error::TendrilError;
    use crate::model::{Bounds, OpenWindow};

    const PAPER: Rgba<u8> = Rgba([250, 250, 250, 255]);
    const INK: Rgba<u8> = Rgba([20, 20, 20, 255]);

    fn page(marks: &[(u32, u32, u32, u32)]) -> RgbaImage {
        let mut page = RgbaImage::from_pixel(400, 300, PAPER);
        for &(x, y, width, height) in marks {
            for dy in 0..height {
                for dx in 0..width {
                    page.put_pixel(x + dx, y + dy, INK);
                }
            }
        }
        page
    }

    /// Shows its pictures in order, then the last one for ever.
    struct Slides {
        pictures: RefCell<Vec<RgbaImage>>,
        target_size: Option<(u32, u32)>,
        windows: RefCell<Vec<Vec<OpenWindow>>>,
    }

    impl Slides {
        fn new(mut pictures: Vec<RgbaImage>) -> Self {
            pictures.reverse();
            Self {
                pictures: RefCell::new(pictures),
                target_size: Some((400, 300)),
                windows: RefCell::new(Vec::new()),
            }
        }
    }

    impl Eyes for Slides {
        fn look(&self) -> Result<RgbaImage, TendrilError> {
            let mut pictures = self.pictures.borrow_mut();
            if pictures.len() > 1 {
                return Ok(pictures.pop().expect("a picture is left"));
            }
            pictures
                .last()
                .cloned()
                .ok_or_else(|| TendrilError::execution_failure("gone", "the window is gone", None))
        }

        fn desktop(&self) -> Option<Desktop> {
            Some(Desktop {
                windows: self.windows.borrow_mut().pop().unwrap_or_default(),
                target_size: self.target_size,
            })
        }
    }

    fn run(slides: &Slides, settle_ms: u64) -> crate::model::ScreenReport {
        act_and_look(
            slides,
            Duration::from_millis(settle_ms),
            &PictureLimits::default(),
            || Ok(()),
        )
        .expect("the act succeeds")
        .1
    }

    #[test]
    fn each_changed_field_gets_its_own_box() {
        let boxes = changed_boxes(
            &page(&[]),
            &page(&[(40, 40, 60, 10), (40, 100, 90, 10), (300, 250, 20, 20)]),
        );
        assert_eq!(
            boxes,
            vec![
                Bounds {
                    x: 40,
                    y: 40,
                    width: 60,
                    height: 10
                },
                Bounds {
                    x: 40,
                    y: 100,
                    width: 90,
                    height: 10
                },
                Bounds {
                    x: 300,
                    y: 250,
                    width: 20,
                    height: 20
                },
            ]
        );
    }

    #[test]
    fn words_on_one_line_share_a_box() {
        let boxes = changed_boxes(&page(&[]), &page(&[(40, 40, 30, 10), (76, 40, 30, 10)]));
        assert_eq!(
            boxes,
            vec![Bounds {
                x: 40,
                y: 40,
                width: 66,
                height: 10
            }]
        );
    }

    #[test]
    fn a_shade_nobody_would_notice_is_not_a_change() {
        let title = |grey: u8| {
            let mut picture = page(&[]);
            for y in 11..23 {
                for x in 85..134 {
                    picture.put_pixel(x, y, Rgba([grey, grey, grey, 255]));
                }
            }
            picture
        };
        assert!(changed_boxes(&title(89), &title(76)).is_empty());
        assert_eq!(changed_boxes(&title(89), &title(69)).len(), 1);
    }

    #[test]
    fn a_blinking_text_cursor_is_not_a_change() {
        assert!(changed_boxes(&page(&[]), &page(&[(40, 40, 2, 18)])).is_empty());
    }

    #[test]
    fn many_changes_are_joined_into_a_few_boxes() {
        let marks = (0..40)
            .map(|index| (10 + index % 8 * 48, 10 + index / 8 * 56, 10, 10))
            .collect::<Vec<_>>();
        let boxes = changed_boxes(&page(&[]), &page(&marks));
        assert!(!boxes.is_empty() && boxes.len() <= super::MAX_BOXES);
    }

    #[test]
    fn a_run_waits_until_the_screen_stops_changing() {
        let slides = Slides::new(vec![
            page(&[]),
            page(&[(40, 40, 20, 10)]),
            page(&[(40, 40, 40, 10)]),
            page(&[(40, 40, 60, 10)]),
        ]);
        let report = run(&slides, DEFAULT_SETTLE_MS);
        assert!(report.settled);
        assert_eq!(report.summary, "1 area changed.");
        assert_eq!(
            report.changes,
            vec![Bounds {
                x: 40,
                y: 40,
                width: 60,
                height: 10
            }]
        );
    }

    #[test]
    fn the_picture_has_a_red_box_round_the_change_and_not_over_it() {
        let slides = Slides::new(vec![page(&[]), page(&[(40, 40, 60, 10)])]);
        let picture = run(&slides, DEFAULT_SETTLE_MS).picture.expect("a picture");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(picture.image_base64.expect("the image"))
            .expect("base64");
        let picture = decode(&bytes).expect("an image");
        assert_eq!(*picture.get_pixel(37, 45), BOX_COLOUR);
        assert_eq!(*picture.get_pixel(40, 45), INK);
        assert_eq!(*picture.get_pixel(99, 45), INK);
        assert_eq!(*picture.get_pixel(102, 45), BOX_COLOUR);
    }

    #[test]
    fn nothing_changed_says_so() {
        let report = run(&Slides::new(vec![page(&[])]), DEFAULT_SETTLE_MS);
        assert_eq!(report.summary, "Nothing changed.");
        assert_eq!(report.changed, Some(false));
        assert!(report.settled && report.changes.is_empty());
    }

    #[test]
    fn a_screen_that_never_settles_is_reported_when_time_is_up() {
        let slides = Slides::new(
            (0..40)
                .map(|step| page(&[(step * 9, 40, 8, 8)]))
                .collect::<Vec<_>>(),
        );
        let report = run(&slides, 200);
        assert!(!report.settled);
        assert!(report.summary.contains("Still changing after"));
    }

    #[test]
    fn boxes_are_in_the_coordinates_that_run_uses() {
        // A 2x display: the picture has twice the pixels of the window.
        let mut slides = Slides::new(vec![page(&[]), page(&[(40, 40, 60, 10)])]);
        slides.target_size = Some((200, 150));
        let report = run(&slides, DEFAULT_SETTLE_MS);
        assert_eq!(
            report.changes,
            vec![Bounds {
                x: 20,
                y: 20,
                width: 30,
                height: 5
            }]
        );
        let to_source = report.picture.expect("a picture").output_to_source;
        assert_eq!((to_source.x_numerator, to_source.x_denominator), (200, 400));
    }

    #[test]
    fn windows_that_open_are_named() {
        let slides = Slides::new(vec![page(&[])]);
        let window = |id: &str, title: &str| OpenWindow {
            id: id.to_owned(),
            title: title.to_owned(),
        };
        *slides.windows.borrow_mut() = vec![
            vec![window("1", "Log"), window("2", "Save as")],
            vec![window("1", "Log")],
        ];
        let report = run(&slides, DEFAULT_SETTLE_MS);
        assert_eq!(
            report.summary,
            "Nothing changed. Opened window 2 \"Save as\"."
        );
    }

    #[test]
    fn a_window_that_closes_is_reported_and_the_run_succeeds() {
        struct Closes(RefCell<bool>);
        impl Eyes for Closes {
            fn look(&self) -> Result<RgbaImage, TendrilError> {
                if self.0.replace(true) {
                    Err(TendrilError::execution_failure("gone", "gone", None))
                } else {
                    Ok(page(&[]))
                }
            }
            fn desktop(&self) -> Option<Desktop> {
                Some(Desktop {
                    windows: Vec::new(),
                    target_size: None,
                })
            }
        }
        let ((), report) = act_and_look(
            &Closes(RefCell::new(false)),
            Duration::from_millis(DEFAULT_SETTLE_MS),
            &PictureLimits::default(),
            || Ok(()),
        )
        .expect("the act succeeds");
        assert_eq!(report.summary, "The window closed.");
        assert_eq!(report.changed, Some(true));
    }
}
