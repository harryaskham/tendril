//! A window by its title or its program, for a caller that has not listed the windows.

use serde_json::json;

use crate::controls::plain;
use crate::error::{ErrorDetails, TendrilError};
use crate::model::TargetSelector;
use crate::platform::{
    CaptureTargetKind, PlatformAdapter, TargetDescriptor, TargetDiscoveryRequest,
};

/// How many windows an error lists.
const MAX_LISTED: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Use {
    /// A part of the title is enough: a wrong picture costs nothing.
    Look,
    /// The whole title or program name: input in the wrong window cannot be taken back.
    Act,
}

/// The same target with its id, if it was a window given by name.
///
/// What looks like an id is left alone, so that the id of a window that has gone never finds another
/// with that number in its title.
pub(crate) fn with_id(
    target: &TargetSelector,
    adapter: &dyn PlatformAdapter,
    purpose: Use,
) -> Result<TargetSelector, TendrilError> {
    let TargetSelector::Window { id: wanted } = target else {
        return Ok(target.clone());
    };
    if looks_like_an_id(wanted) {
        return Ok(target.clone());
    }
    // The command itself says best why the windows cannot be listed.
    let Ok(inventory) = adapter.discover_targets(&TargetDiscoveryRequest) else {
        return Ok(target.clone());
    };
    let windows = inventory
        .targets
        .iter()
        .filter(|target| target.kind == CaptureTargetKind::Window)
        .collect::<Vec<_>>();
    find(wanted, &windows, purpose).map(|window| TargetSelector::Window {
        id: window.id.clone(),
    })
}

fn looks_like_an_id(wanted: &str) -> bool {
    let digits = wanted.strip_prefix("0x").unwrap_or(wanted);
    !digits.is_empty()
        && digits.chars().all(|digit| {
            digit.is_ascii_digit() || (digits.len() < wanted.len() && digit.is_ascii_hexdigit())
        })
}

fn find<'a>(
    wanted: &str,
    windows: &[&'a TargetDescriptor],
    purpose: Use,
) -> Result<&'a TargetDescriptor, TendrilError> {
    if let Some(window) = windows.iter().find(|window| window.id == wanted) {
        return Ok(window);
    }
    let loosely = plain(wanted);
    let those = |is_it: &dyn Fn(&TargetDescriptor) -> bool| {
        windows
            .iter()
            .filter(|window| is_it(window))
            .copied()
            .collect::<Vec<_>>()
    };
    let whole = [
        those(&|window| titles(window).any(|title| title.trim() == wanted.trim())),
        those(&|window| titles(window).any(|title| plain(title) == loosely)),
        those(&|window| program(window).is_some_and(|name| plain(name) == loosely)),
    ];
    let part = those(&|window| {
        titles(window)
            .chain(program(window))
            .any(|name| plain(name).contains(&loosely))
    });
    let nothing_asked = loosely.is_empty();
    let found = whole
        .into_iter()
        .find(|found| !found.is_empty() && !nothing_asked)
        .or_else(|| (purpose == Use::Look && !nothing_asked).then(|| part.clone()))
        .unwrap_or_default();
    match found.as_slice() {
        [one] => Ok(one),
        [] => Err(not_found(wanted, &part, windows, nothing_asked)),
        several => Err(several_of(wanted, several)),
    }
}

fn titles(window: &TargetDescriptor) -> impl Iterator<Item = &str> {
    window
        .title
        .as_deref()
        .into_iter()
        .chain([window.name.as_str()])
        .filter(|title| !title.trim().is_empty())
}

fn program(window: &TargetDescriptor) -> Option<&str> {
    window
        .app_name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
}

fn not_found(
    wanted: &str,
    part: &[&TargetDescriptor],
    windows: &[&TargetDescriptor],
    nothing_asked: bool,
) -> TendrilError {
    let close = !part.is_empty() && !nothing_asked;
    let (heading, listed) = if close {
        ("Did you mean:", part)
    } else {
        ("Windows:", windows)
    };
    let lines = if listed.is_empty() {
        "There are no windows.".to_owned()
    } else {
        format!("{heading}\n  {}", lines(listed))
    };
    TendrilError::TargetNotFound {
        code: "target_not_found",
        message: format!("There is no window called \"{wanted}\". Nothing was done. {lines}"),
        details: Some(ErrorDetails(json!({
            "target_kind": "window",
            "target_id": wanted,
            "found": shown(listed),
        }))),
    }
}

fn several_of(wanted: &str, windows: &[&TargetDescriptor]) -> TendrilError {
    TendrilError::validation(format!(
        "{} windows fit \"{wanted}\". Nothing was done. Use an id:\n  {}",
        windows.len(),
        lines(windows)
    ))
    .with_code("target_ambiguous")
    .with_detail_entry("target_kind", json!("window"))
    .with_detail_entry("target_id", json!(wanted))
    .with_detail_entry("found", shown(windows))
}

/// `"Trail log" 0x400002, form`
fn lines(windows: &[&TargetDescriptor]) -> String {
    let mut lines = windows
        .iter()
        .take(MAX_LISTED)
        .map(|window| {
            let title = titles(window).next().unwrap_or_default();
            let program = program(window)
                .filter(|name| *name != title)
                .map_or_else(String::new, |name| format!(", {name}"));
            format!("\"{title}\" {}{program}", window.id)
        })
        .collect::<Vec<_>>();
    if windows.len() > MAX_LISTED {
        lines.push(format!("and {} more", windows.len() - MAX_LISTED));
    }
    lines.join("\n  ")
}

fn shown(windows: &[&TargetDescriptor]) -> serde_json::Value {
    windows
        .iter()
        .take(MAX_LISTED)
        .map(|window| {
            json!({
                "id": window.id,
                "title": titles(window).next(),
                "app_name": program(window),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Use, find, looks_like_an_id};
    use crate::model::{Bounds, ScaleFactor};
    use crate::platform::{CaptureTargetKind, TargetDescriptor};

    fn window(id: &str, title: &str, program: &str) -> TargetDescriptor {
        TargetDescriptor {
            id: id.to_owned(),
            title: (!title.is_empty()).then(|| title.to_owned()),
            kind: CaptureTargetKind::Window,
            name: if title.is_empty() { program } else { title }.to_owned(),
            bounds: Bounds {
                x: 0,
                y: 0,
                width: 10,
                height: 10,
            },
            scale_factor: ScaleFactor {
                numerator: 1,
                denominator: 1,
            },
            capture_supported: true,
            input_supported: true,
            app_name: Some(program.to_owned()),
            process_id: None,
            diagnostics: Vec::new(),
        }
    }

    fn desktop() -> Vec<TargetDescriptor> {
        vec![
            window("0x1", "Trail log", "form"),
            window("0x2", "Invoice 77", "Ledger"),
            window("0x3", "Route notes", "Editor"),
            window("0x4", "Birch notes", "Editor"),
            window("0x5", "", "Clock"),
        ]
    }

    fn found(wanted: &str, purpose: Use) -> Result<String, (String, String)> {
        let desktop = desktop();
        find(wanted, &desktop.iter().collect::<Vec<_>>(), purpose)
            .map(|window| window.id.clone())
            .map_err(|error| (error.code().to_owned(), error.to_string()))
    }

    #[test]
    fn a_whole_title_or_program_finds_the_window() {
        for purpose in [Use::Look, Use::Act] {
            assert_eq!(found("Trail log", purpose).as_deref(), Ok("0x1"));
            assert_eq!(found("trail  LOG", purpose).as_deref(), Ok("0x1"));
            assert_eq!(found("ledger", purpose).as_deref(), Ok("0x2"));
            assert_eq!(found("Clock", purpose).as_deref(), Ok("0x5"));
        }
    }

    #[test]
    fn part_of_a_title_is_enough_to_look_and_not_to_act() {
        assert_eq!(found("Trail", Use::Look).as_deref(), Ok("0x1"));
        let (code, message) = found("Trail", Use::Act).expect_err("part of a title");
        assert_eq!(code, "target_not_found");
        assert!(message.contains("Did you mean:\n  \"Trail log\" 0x1, form"));
    }

    #[test]
    fn two_that_fit_are_both_given_back() {
        for purpose in [Use::Look, Use::Act] {
            let (code, message) = found("Editor", purpose).expect_err("two of a program");
            assert_eq!(code, "target_ambiguous");
            assert!(message.contains("0x3") && message.contains("0x4"));
        }
        assert_eq!(
            found("notes", Use::Look).expect_err("two titles").0,
            "target_ambiguous"
        );
    }

    #[test]
    fn a_title_comes_before_a_program() {
        let desktop = [
            window("0x1", "Editor", "Viewer"),
            window("0x2", "Route notes", "Editor"),
        ];
        let desktop = desktop.iter().collect::<Vec<_>>();
        let window = find("Editor", &desktop, Use::Act).expect("the window with that title");
        assert_eq!(window.id, "0x1");
    }

    #[test]
    fn none_that_fits_lists_the_windows() {
        for wanted in ["Weather", "…", "  "] {
            let (code, message) = found(wanted, Use::Look).expect_err("no such window");
            assert_eq!(code, "target_not_found");
            assert!(message.contains("Windows:\n  \"Trail log\" 0x1, form"));
        }
    }

    #[test]
    fn an_id_is_never_taken_for_a_title() {
        for id in ["77", "0x4001", "0xAB"] {
            assert!(looks_like_an_id(id), "{id}");
        }
        for name in ["Invoice 77", "0x", "", "ab12", "0xyz", "1.5"] {
            assert!(!looks_like_an_id(name), "{name}");
        }
    }
}
