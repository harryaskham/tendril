//! The person at a Mac: when they last touched a key or the mouse, and the red edge they see while
//! an agent acts.

use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use crate::execution_lock::default_execution_lock_path;
use crate::person::{Edge, EdgeRequest, Touches};
use crate::platform::CaptureTargetKind;

const EDGE_SCRIPT: &str = include_str!("mac_edge.js");

/// The last input counts as a run's when it came at most this long after the run's note.
const LATE: Duration = Duration::from_millis(150);

/// A run does not wait longer than this for its edge.
const SLOWEST_EDGE: Duration = Duration::from_secs(2);

pub(crate) struct MacTouches {
    watch: tendril_mac::Watch,
    /// The person's last touch before the watch started.
    before: Option<Instant>,
}

impl MacTouches {
    /// `None` when macOS does not let Tendril see input, which takes the permission it also needs
    /// to send any.
    pub(crate) fn start() -> Option<Self> {
        let watch = tendril_mac::Watch::start()?;
        let before = tendril_mac::since_last_input()
            .and_then(|idle| persons_idle(idle, left_by_a_run()))
            .and_then(|idle| Instant::now().checked_sub(idle));
        Some(Self { watch, before })
    }
}

impl Touches for MacTouches {
    fn last(&self) -> Option<Instant> {
        self.watch.last_touch().or(self.before)
    }

    fn ours_ended(&self) {
        let note = note_file();
        let idle = self
            .last()
            .map_or_else(String::new, |last| last.elapsed().as_millis().to_string());
        if let Some(directory) = note.parent()
            && std::fs::create_dir_all(directory).is_ok()
        {
            let _ = std::fs::write(note, idle);
        }
    }
}

/// macOS remembers when the last input came, but not from whom. So a run leaves a note when its
/// own input ends: how long the person had been idle by then.
struct Note {
    age: Duration,
    idle: Option<Duration>,
}

fn note_file() -> PathBuf {
    default_execution_lock_path().join("persons-idle-ms")
}

fn left_by_a_run() -> Option<Note> {
    let written = std::fs::metadata(note_file()).ok()?.modified().ok()?;
    let idle = std::fs::read_to_string(note_file()).ok()?;
    Some(Note {
        age: SystemTime::now().duration_since(written).ok()?,
        idle: idle.trim().parse().ok().map(Duration::from_millis),
    })
}

/// How long the person has been idle, from the time since any input. `None`: nobody was seen.
fn persons_idle(since_any: Duration, note: Option<Note>) -> Option<Duration> {
    match note {
        Some(note) if since_any + LATE >= note.age => note.idle.map(|idle| idle + note.age),
        _ => Some(since_any),
    }
}

pub(crate) struct MacEdge {
    drawing: Child,
    label: tempfile::TempPath,
    in_the_way: bool,
}

impl MacEdge {
    pub(crate) fn show(request: &EdgeRequest<'_>, label: &str) -> Option<Self> {
        let mut file = tempfile::Builder::new()
            .prefix("tendril-edge-")
            .tempfile()
            .ok()?;
        file.write_all(label.as_bytes()).ok()?;
        let path = file.into_temp_path();
        let bounds = request.bounds;
        let mut drawing = Command::new("osascript")
            .args(["-l", "JavaScript", "-"])
            .args([bounds.x.to_string(), bounds.y.to_string()])
            .args([bounds.width.to_string(), bounds.height.to_string()])
            .arg(&path)
            .arg(std::process::id().to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        drawing
            .stdin
            .take()?
            .write_all(EDGE_SCRIPT.as_bytes())
            .ok()?;
        // They see it before anything happens, and it does not come up in the middle of a click.
        let mut says = drawing.stdout.take()?;
        let (up, is_up) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = says.read(&mut [0; 8]);
            let _ = up.send(());
        });
        let _ = is_up.recv_timeout(SLOWEST_EDGE);
        Some(Self {
            drawing,
            label: path,
            in_the_way: request.kind == CaptureTargetKind::Display,
        })
    }
}

impl Edge for MacEdge {
    fn say(&self, what: &str) {
        let _ = std::fs::write(&self.label, what);
    }

    fn is_in_the_way(&self) -> bool {
        self.in_the_way
    }
}

impl Drop for MacEdge {
    fn drop(&mut self) {
        let _ = self.drawing.kill();
        let _ = self.drawing.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{Note, persons_idle};

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn input_after_the_last_run_is_the_persons() {
        let note = Note {
            age: seconds(10),
            idle: None,
        };
        assert_eq!(persons_idle(seconds(2), Some(note)), Some(seconds(2)));
        assert_eq!(persons_idle(seconds(2), None), Some(seconds(2)));
    }

    #[test]
    fn a_runs_own_input_is_not() {
        let nobody = Note {
            age: seconds(1),
            idle: None,
        };
        assert_eq!(persons_idle(seconds(1), Some(nobody)), None);
        let they_typed_before_it = Note {
            age: seconds(1),
            idle: Some(seconds(4)),
        };
        assert_eq!(
            persons_idle(seconds(2), Some(they_typed_before_it)),
            Some(seconds(5))
        );
    }
}
