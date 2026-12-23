//! The person at the desktop goes first.
//!
//! A run waits until they have paused, a red edge round the window says who is acting and what
//! they are doing, and any key or mouse movement of theirs stops the run where it is.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::controls::Controls;
use crate::error::TendrilError;
use crate::model::{Bounds, InputAction};
use crate::platform::{CaptureTargetKind, PlatformKind, Steps};

/// Names the agent when `--agent` does not. `--remote` takes it along.
pub(crate) const AGENT_ENV: &str = "TENDRIL_AGENT";

/// An edge that is gone sooner is only a flash.
const EDGE_SHOWS_FOR: Duration = Duration::from_millis(600);

/// Text goes in pieces of this many characters, to stop in the middle of a long one.
const PIECE: usize = 24;

const SLICE: Duration = Duration::from_millis(50);

/// What a platform knows about the person's keys and mouse.
pub trait Touches {
    /// When they last touched one. `None` when they have not, or when it cannot be told.
    fn last(&self) -> Option<Instant>;

    /// Tendril's own input has ended. For platforms that remember only when the last input came.
    fn ours_ended(&self) {}
}

/// A red edge on the screen. It goes when dropped.
pub trait Edge {
    fn say(&self, what: &str);

    /// Whether the edge would be in a picture of the target.
    fn is_in_the_way(&self) -> bool;
}

/// Where to draw an edge.
pub struct EdgeRequest<'a> {
    pub target_id: &'a str,
    pub kind: CaptureTargetKind,
    pub bounds: &'a Bounds,
}

/// Who is acting, in their own words.
#[derive(Debug, Clone, Default)]
pub(crate) struct Who {
    pub agent: Option<String>,
    pub doing: Option<String>,
}

impl Who {
    fn is(&self, action: Option<&InputAction>) -> String {
        let agent = self.agent.as_deref().unwrap_or("An agent");
        let doing = self
            .doing
            .clone()
            .unwrap_or_else(|| action.map_or_else(|| "using this window".to_owned(), doing));
        format!(
            "{} is {}. Any key or the mouse stops it.",
            shortened(agent, 40),
            shortened(doing.trim_end_matches('.'), 60)
        )
    }
}

fn shortened(text: &str, most: usize) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() <= most {
        return text;
    }
    let mut short = text.chars().take(most - 1).collect::<String>();
    short.push('…');
    short
}

fn doing(action: &InputAction) -> String {
    match action {
        InputAction::Fill { field, .. } if !field.starts_with('@') => {
            format!("filling in {field}")
        }
        InputAction::ElementClick { id, .. } if !id.starts_with('@') => format!("clicking {id}"),
        InputAction::Fill { .. }
        | InputAction::Send { .. }
        | InputAction::KeyTap { .. }
        | InputAction::Hold { .. }
        | InputAction::Release { .. } => "typing".to_owned(),
        InputAction::Scroll { .. } => "scrolling".to_owned(),
        InputAction::Drag { .. } => "dragging".to_owned(),
        InputAction::Wait { .. } => "waiting for this window".to_owned(),
        InputAction::ElementClick { .. }
        | InputAction::Click { .. }
        | InputAction::DoubleClick { .. }
        | InputAction::PointerMove { .. } => "using the mouse".to_owned(),
    }
}

/// The desktop a run acts on, with the person who may be at it.
pub(crate) struct Desk {
    pub touches: Option<Box<dyn Touches>>,
    /// They have paused when they touched nothing for this long.
    pub pause: Duration,
    /// How long a run waits for that before it gives up.
    pub patience: Duration,
    pub who: Who,
    pub shows_edge: bool,
    pub takes_pictures: bool,
    edge: RefCell<Option<Box<dyn Edge>>>,
    edge_since: Cell<Option<Instant>>,
}

impl Desk {
    /// A desktop with nobody at it, and no edge.
    pub(crate) fn empty() -> Self {
        Self {
            touches: None,
            pause: Duration::ZERO,
            patience: Duration::ZERO,
            who: Who::default(),
            shows_edge: false,
            takes_pictures: false,
            edge: RefCell::new(None),
            edge_since: Cell::new(None),
        }
    }

    fn last_touch(&self) -> Option<Instant> {
        if self.pause.is_zero() {
            return None;
        }
        self.touches.as_ref()?.last()
    }

    /// Wait until the person has paused. Gives up at `started` plus the desk's patience: the
    /// caller is told, and never takes the desktop by itself. Answers how long it waited.
    pub(crate) fn wait_for_pause(&self, started: Instant) -> Result<Duration, TendrilError> {
        let mut since = None;
        let waited = |since: Option<Instant>| since.map_or(Duration::ZERO, |at| at.elapsed());
        loop {
            let Some(last) = self.last_touch() else {
                return Ok(waited(since));
            };
            let left = self.pause.saturating_sub(last.elapsed());
            if left.is_zero() {
                return Ok(waited(since));
            }
            since.get_or_insert_with(Instant::now);
            if started.elapsed() >= self.patience {
                return Err(TendrilError::execution_failure(
                    "person_busy",
                    format!(
                        "The person at this desktop is using it, and did not pause in {} seconds. Nothing was done. Do something else and try again later, or ask them for a turn.",
                        self.patience.as_secs()
                    ),
                    None,
                )
                .with_detail_entry("waited_ms", json!(started.elapsed().as_millis()))
                .with_detail_entry("actions_done", json!(0)));
            }
            std::thread::sleep(left.clamp(Duration::from_millis(1), SLICE * 4));
        }
    }

    /// Put the edge up, if there is one and nobody turned it off.
    pub(crate) fn show_edge(&self, draw: impl FnOnce(&str) -> Option<Box<dyn Edge>>) {
        if self.shows_edge {
            *self.edge.borrow_mut() = draw(&self.who.is(None));
            self.edge_since.set(Some(Instant::now()));
        }
    }

    fn say(&self, action: &InputAction) {
        if let Some(edge) = self.edge.borrow().as_ref() {
            edge.say(&self.who.is(Some(action)));
        }
    }

    /// The input has ended. The edge stays while the screen settles, unless it is in the picture.
    pub(crate) fn input_ended(&self) {
        if let Some(touches) = &self.touches {
            touches.ours_ended();
        }
        let goes_now = self
            .edge
            .borrow()
            .as_ref()
            .is_some_and(|edge| edge.is_in_the_way() || !self.takes_pictures);
        if goes_now {
            if let Some(since) = self.edge_since.get() {
                std::thread::sleep(EDGE_SHOWS_FOR.saturating_sub(since.elapsed()));
            }
            self.take_edge_down();
        }
    }

    pub(crate) fn take_edge_down(&self) {
        self.edge.borrow_mut().take();
    }
}

/// One run's turn at the desktop.
pub(crate) struct Turn<'a> {
    pub desk: &'a Desk,
    pub controls: Controls<'a>,
    pub started: Instant,
    pub total: usize,
    pub platform: PlatformKind,
}

impl Steps for Turn<'_> {
    fn ready(&self, index: usize, action: &InputAction) -> Result<Vec<InputAction>, TendrilError> {
        self.check(index)?;
        self.desk.say(action);
        if let InputAction::Wait { duration_ms } = action {
            let until = Instant::now() + Duration::from_millis(*duration_ms);
            loop {
                self.check(index)?;
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Ok(Vec::new());
                }
                std::thread::sleep(left.min(SLICE));
            }
        }
        let ready = self.controls.ready(index, action)?;
        Ok(ready
            .into_iter()
            .flat_map(|action| in_pieces(action, self.platform))
            .collect())
    }

    fn check(&self, index: usize) -> Result<(), TendrilError> {
        if self
            .desk
            .last_touch()
            .is_none_or(|last| last <= self.started)
        {
            return Ok(());
        }
        self.desk.take_edge_down();
        let done = match index {
            0 => "Nothing was finished".to_owned(),
            done => format!("{done} of {} actions were done", self.total),
        };
        Err(TendrilError::execution_failure(
            "stopped_by_person",
            format!(
                "Stopped: the person at this desktop touched a key or the mouse. {done}. Look again before you go on, because the last one may be half done."
            ),
            Some(index),
        )
        .with_detail_entry("actions_done", json!(index)))
    }
}

fn in_pieces(action: InputAction, platform: PlatformKind) -> Vec<InputAction> {
    let InputAction::Send { text } = &action else {
        return vec![action];
    };
    // macOS stops in the middle of a text by itself. On Linux, text outside the keyboard map is
    // pasted in one go.
    let whole = platform == PlatformKind::MacOs
        || (platform == PlatformKind::Linux && !text.is_ascii())
        || text.len() <= PIECE;
    if whole {
        return vec![action];
    }
    text.chars()
        .collect::<Vec<_>>()
        .chunks(PIECE)
        .map(|piece| InputAction::Send {
            text: piece.iter().collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use super::{Desk, Edge, Touches, Who, in_pieces};
    use crate::model::InputAction;
    use crate::platform::PlatformKind;

    /// Touches a key every time it is asked, until `until`.
    struct Typing {
        until: Instant,
    }

    impl Touches for Typing {
        fn last(&self) -> Option<Instant> {
            Some(self.until.min(Instant::now()))
        }
    }

    fn desk(typing_for: u64, patience: u64) -> Desk {
        Desk {
            touches: Some(Box::new(Typing {
                until: Instant::now() + Duration::from_millis(typing_for),
            })),
            pause: Duration::from_millis(120),
            patience: Duration::from_millis(patience),
            ..Desk::empty()
        }
    }

    #[test]
    fn a_run_waits_until_they_pause() {
        let started = Instant::now();
        let waited = desk(150, 5_000)
            .wait_for_pause(started)
            .expect("they paused");
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(270), "{took:?}");
        assert!(
            !waited.is_zero() && waited <= took,
            "{waited:?} of {took:?}"
        );
    }

    #[test]
    fn a_run_that_waited_long_is_told_and_does_not_start() {
        let error = desk(60_000, 200)
            .wait_for_pause(Instant::now())
            .expect_err("they never paused");
        assert_eq!(error.code(), "person_busy");
        assert_eq!(error.details().expect("details")["actions_done"], 0);
    }

    #[test]
    fn a_pause_of_zero_turns_it_off() {
        let mut desk = desk(60_000, 200);
        desk.pause = Duration::ZERO;
        let waited = desk.wait_for_pause(Instant::now()).expect("no waiting");
        assert!(waited.is_zero());
    }

    #[test]
    fn the_edge_names_the_agent_and_what_it_does() {
        let mut who = Who {
            agent: Some("playground".to_owned()),
            doing: None,
        };
        let fill = InputAction::Fill {
            field: "Trail".to_owned(),
            text: "secret".to_owned(),
        };
        assert_eq!(
            who.is(Some(&fill)),
            "playground is filling in Trail. Any key or the mouse stops it."
        );
        who.doing = Some("filling in the trail log.".to_owned());
        assert_eq!(
            who.is(Some(&fill)),
            "playground is filling in the trail log. Any key or the mouse stops it."
        );
        assert!(Who::default().is(None).starts_with("An agent is "));
    }

    struct Shown {
        up: Rc<Cell<bool>>,
        in_the_way: bool,
    }

    impl Edge for Shown {
        fn say(&self, _what: &str) {}

        fn is_in_the_way(&self) -> bool {
            self.in_the_way
        }
    }

    impl Drop for Shown {
        fn drop(&mut self) {
            self.up.set(false);
        }
    }

    #[test]
    fn an_edge_that_would_be_in_the_picture_goes_before_it_is_taken() {
        for in_the_way in [true, false] {
            let up = Rc::new(Cell::new(true));
            let desk = Desk {
                shows_edge: true,
                takes_pictures: true,
                ..Desk::empty()
            };
            let edge = Shown {
                up: Rc::clone(&up),
                in_the_way,
            };
            desk.show_edge(|_| Some(Box::new(edge)));
            desk.input_ended();
            assert_eq!(up.get(), !in_the_way);
        }
    }

    #[test]
    fn long_text_goes_in_pieces_that_add_up() {
        let text = "Fog lifted at the saddle, and the lake came into view.".to_owned();
        let pieces = in_pieces(
            InputAction::Send { text: text.clone() },
            PlatformKind::Linux,
        );
        assert_eq!(pieces.len(), 3);
        let joined = pieces
            .iter()
            .map(|piece| match piece {
                InputAction::Send { text } => text.as_str(),
                other => panic!("{other:?}"),
            })
            .collect::<String>();
        assert_eq!(joined, text);
    }
}
