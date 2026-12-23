//! Finding the one control an action means.
//!
//! A control is named by what it says (`click("Save")`), or by the id `list-elements` gave it
//! (`click(@k7q2xd)`). Either way it is looked up on a fresh list, just before the action. When
//! two controls match, or none does, nothing is pressed and the caller gets what was found.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::TendrilError;
use crate::model::{
    Bounds, ElementDescriptor, ElementListInput, InputAction, ModifierKey, MouseButton,
    TargetSelector,
};
use crate::platform::{PlatformAdapter, PlatformKind, TargetDescriptor};

/// How long a control may take to appear after the action before it.
const APPEARS_WITHIN: Duration = Duration::from_secs(2);
const LOOK_EVERY: Duration = Duration::from_millis(200);

/// The most controls to list when a name matches none.
const MAX_LISTED: usize = 30;

/// The first character of an id that Tendril gave out.
const ID_MARK: char = '@';
const ID_LETTERS: &[u8] = b"23456789abcdefghjkmnpqrstvwxyz";

/// Give every control without an id one that says what the control is, not where it stands in the
/// list. It stays the same when other controls come and go, and stops matching when the control
/// itself does. Controls with the same kind and name also count their number and their place.
pub(crate) fn assign_ids(elements: &mut [ElementDescriptor]) {
    let what = |element: &ElementDescriptor| {
        (
            element.target.as_ref().map(|target| target.id().to_owned()),
            element.role.clone(),
            element.name.clone(),
        )
    };
    let mut alike = HashMap::new();
    for element in elements.iter() {
        *alike.entry(what(element)).or_insert(0_usize) += 1;
    }
    let origin = elements
        .iter()
        .find_map(|element| element.bounds.as_ref())
        .map_or((0, 0), |bounds| (bounds.x, bounds.y));
    for element in elements {
        if !element.id.trim().is_empty() {
            continue;
        }
        let what = what(element);
        let count = alike[&what];
        let place = (count > 1).then(|| {
            element.bounds.as_ref().map(|bounds| {
                (
                    count,
                    bounds.x.saturating_sub(origin.0),
                    bounds.y.saturating_sub(origin.1),
                )
            })
        });
        element.id = short_id(&format!("{what:?}{place:?}"));
    }
}

/// Six letters and digits from a 64-bit FNV-1a hash.
fn short_id(what: &str) -> String {
    let mut hash = what.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let base = ID_LETTERS.len() as u64;
    let mut id = String::from(ID_MARK);
    for _ in 0..6 {
        id.push(char::from(
            ID_LETTERS[usize::try_from(hash % base).unwrap_or(0)],
        ));
        hash /= base;
    }
    id
}

/// What an action asks for.
struct Wanted<'a> {
    control: &'a str,
    kind: Option<&'a str>,
}

impl<'a> Wanted<'a> {
    fn of(action: &'a InputAction) -> Option<Self> {
        match action {
            InputAction::ElementClick { id, kind } => Some(Self {
                control: id,
                kind: kind.as_deref(),
            }),
            InputAction::Fill { field, .. } => Some(Self {
                control: field,
                kind: Some("field"),
            }),
            _ => None,
        }
    }

    fn describe(&self) -> String {
        format!("{} \"{}\"", self.kind.unwrap_or("control"), self.control)
    }
}

enum Miss<'a> {
    /// The id is not on the list any more.
    Changed,
    None,
    Several(Vec<&'a ElementDescriptor>),
}

fn find<'a>(
    wanted: &Wanted<'_>,
    elements: &'a [ElementDescriptor],
) -> Result<&'a ElementDescriptor, Miss<'a>> {
    let by_id = elements
        .iter()
        .filter(|element| element.id == wanted.control)
        .collect::<Vec<_>>();
    match by_id.as_slice() {
        [] if wanted.control.starts_with(ID_MARK) => return Err(Miss::Changed),
        [] => {}
        [one] => return Ok(one),
        _ => return Err(Miss::Several(by_id)),
    }

    let of_kind = elements
        .iter()
        .filter(|element| match wanted.kind {
            Some(kind) => is_kind(&element.role, kind),
            None => !holds_other_controls(&element.role),
        })
        .collect::<Vec<_>>();
    let exact = |element: &&&ElementDescriptor| element.name.trim() == wanted.control.trim();
    let loose = |element: &&&ElementDescriptor| plain(&element.name) == plain(wanted.control);
    let mut named = of_kind.iter().filter(exact).copied().collect::<Vec<_>>();
    if named.is_empty() {
        named = of_kind.iter().filter(loose).copied().collect();
    }
    // A label often says the same as the control beside it or round it.
    if named.iter().any(|element| can_be_worked(&element.role)) {
        named.retain(|element| can_be_worked(&element.role));
    }
    let inner = named
        .iter()
        .filter(|outer| {
            !named
                .iter()
                .any(|inner| !std::ptr::eq(**outer, *inner) && is_round(outer, inner))
        })
        .copied()
        .collect::<Vec<_>>();
    match inner.as_slice() {
        [] => Err(Miss::None),
        [one] => Ok(one),
        _ => Err(Miss::Several(inner)),
    }
}

/// Capitals, spacing, and a closing colon or ellipsis make no difference.
pub(crate) fn plain(name: &str) -> String {
    name.trim()
        .trim_end_matches(['.', '…', ':', '*', ' '])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// One word for the many names platforms have for the same kind of control.
fn kind_of(role: &str) -> String {
    let role = role
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>()
        .to_ascii_lowercase();
    match role.as_str() {
        "pushbutton" | "togglebutton" | "popupbutton" | "menubutton" | "pushbuttonmenu" => "button",
        "text" | "entry" | "textfield" | "textarea" | "textbox" | "passwordtext"
        | "searchfield" | "securetextfield" | "edit" | "spinbutton" => "field",
        "pagetab" => "tab",
        "checkmenuitem" | "radiomenuitem" | "menubaritem" => "menuitem",
        "statictext" | "static" | "label" | "heading" | "paragraph" => "label",
        "row" | "cell" | "tablecell" | "treeitem" | "outlinerow" => "listitem",
        "hyperlink" => "link",
        _ => return role,
    }
    .to_owned()
}

fn is_kind(role: &str, kind: &str) -> bool {
    let (is, wanted) = (kind_of(role), kind_of(kind));
    // A combo box can be typed into. A label called "text" is not a field.
    is == wanted || (wanted == "field" && is == "combobox")
}

fn can_be_worked(role: &str) -> bool {
    matches!(
        kind_of(role).as_str(),
        "button"
            | "field"
            | "combobox"
            | "checkbox"
            | "radiobutton"
            | "switch"
            | "link"
            | "tab"
            | "menu"
            | "menuitem"
            | "slider"
            | "listitem"
            | "disclosuretriangle"
            | "incrementor"
            | "colorwell"
    )
}

fn holds_other_controls(role: &str) -> bool {
    let kind = kind_of(role);
    kind.starts_with("document")
        || matches!(
            kind.as_str(),
            "window"
                | "x11window"
                | "display"
                | "frame"
                | "application"
                | "dialog"
                | "panel"
                | "filler"
                | "group"
                | "pane"
                | "scrollpane"
                | "scrollarea"
                | "splitpane"
                | "splitgroup"
                | "viewport"
                | "section"
                | "webarea"
        )
}

/// `outer` covers `inner`, so a click in the middle of `inner` presses both.
fn is_round(outer: &ElementDescriptor, inner: &ElementDescriptor) -> bool {
    let (Some(outer), Some(inner)) = (&outer.bounds, &inner.bounds) else {
        return false;
    };
    outer != inner
        && outer.x <= inner.x
        && outer.y <= inner.y
        && right(outer) >= right(inner)
        && bottom(outer) >= bottom(inner)
}

fn right(bounds: &Bounds) -> i64 {
    i64::from(bounds.x) + i64::from(bounds.width)
}

fn bottom(bounds: &Bounds) -> i64 {
    i64::from(bounds.y) + i64::from(bounds.height)
}

/// The middle of the part of a control that is inside the target, in the coordinates `run` takes.
fn point_in(target: &Bounds, control: &Bounds) -> Option<(i32, i32)> {
    let left = i64::from(control.x.max(target.x));
    let top = i64::from(control.y.max(target.y));
    let right = right(control).min(self::right(target));
    let bottom = bottom(control).min(self::bottom(target));
    if left >= right || top >= bottom {
        return None;
    }
    let x = i32::try_from((left + right) / 2 - i64::from(target.x)).ok()?;
    let y = i32::try_from((top + bottom) / 2 - i64::from(target.y)).ok()?;
    Some((x, y))
}

/// Looks up the controls a run names, each just before it is needed.
pub(crate) struct Controls<'a> {
    adapter: &'a dyn PlatformAdapter,
    selector: &'a TargetSelector,
    target: &'a TargetDescriptor,
    /// The list read before the run started, until something is done that could change it.
    first_list: RefCell<Option<Vec<ElementDescriptor>>>,
}

impl<'a> Controls<'a> {
    /// Check the names before anything is sent, so that a wrong one costs nothing.
    ///
    /// A control that is not there yet is no mistake when an earlier action may bring it.
    pub(crate) fn check(
        adapter: &'a dyn PlatformAdapter,
        selector: &'a TargetSelector,
        target: &'a TargetDescriptor,
        actions: &[InputAction],
    ) -> Result<Self, TendrilError> {
        let controls = Self {
            adapter,
            selector,
            target,
            first_list: RefCell::new(None),
        };
        if actions.iter().all(|action| Wanted::of(action).is_none()) {
            return Ok(controls);
        }
        let elements = controls.list()?;
        let mut acted = false;
        for (index, action) in actions.iter().enumerate() {
            if let Some(wanted) = Wanted::of(action) {
                match find(&wanted, &elements) {
                    Ok(element) => {
                        controls.point(&wanted, element)?;
                    }
                    Err(Miss::None) if acted => {}
                    Err(miss) => return Err(controls.missed(&wanted, &miss, &elements, index, 0)),
                }
            }
            acted |= !changes_nothing(action);
        }
        *controls.first_list.borrow_mut() = Some(elements);
        Ok(controls)
    }

    fn list(&self) -> Result<Vec<ElementDescriptor>, TendrilError> {
        let output = self.adapter.list_elements(&ElementListInput {
            target: Some(self.selector.clone()),
            include_offscreen: false,
        })?;
        Ok(output.elements)
    }

    fn point(
        &self,
        wanted: &Wanted<'_>,
        element: &ElementDescriptor,
    ) -> Result<(i32, i32), TendrilError> {
        element
            .bounds
            .as_ref()
            .and_then(|bounds| point_in(&self.target.bounds, bounds))
            .ok_or_else(|| {
                TendrilError::unsupported_capability(
                    "element_bounds_unavailable",
                    format!(
                        "{} has no place inside the window to click",
                        wanted.describe()
                    ),
                    Some(json!({ "found": self.shown(element) })),
                )
            })
    }

    /// Find the control now, on a fresh list.
    fn locate(&self, wanted: &Wanted<'_>, index: usize) -> Result<(i32, i32), TendrilError> {
        if let Some(elements) = self.first_list.take() {
            if let Ok(element) = find(wanted, &elements) {
                return self.point(wanted, element);
            }
        }
        let started = Instant::now();
        loop {
            let elements = self.list()?;
            match find(wanted, &elements) {
                Ok(element) => return self.point(wanted, element),
                Err(Miss::None) if started.elapsed() < APPEARS_WITHIN => {
                    std::thread::sleep(LOOK_EVERY);
                }
                Err(miss) => return Err(self.missed(wanted, &miss, &elements, index, index)),
            }
        }
    }

    fn missed(
        &self,
        wanted: &Wanted<'_>,
        miss: &Miss<'_>,
        elements: &[ElementDescriptor],
        index: usize,
        done: usize,
    ) -> TendrilError {
        let (code, what, found) = match miss {
            Miss::Changed => (
                "control_changed",
                format!(
                    "{} is not there any more, or is not the control it was.",
                    wanted.control
                ),
                closest(wanted, elements),
            ),
            Miss::None => (
                "control_not_found",
                format!("There is no {}.", wanted.describe()),
                closest(wanted, elements),
            ),
            Miss::Several(found) => (
                "control_ambiguous",
                format!(
                    "{} {}s are called \"{}\".",
                    found.len(),
                    wanted.kind.unwrap_or("control"),
                    wanted.control
                ),
                found.clone(),
            ),
        };
        let done_so_far = match done {
            0 => "Nothing was done.".to_owned(),
            1 => "The action before it was done.".to_owned(),
            count => format!("The {count} actions before it were done."),
        };
        let total = found.len();
        let listed = found.into_iter().take(MAX_LISTED).collect::<Vec<_>>();
        let mut lines = listed
            .iter()
            .map(|element| self.line(element))
            .collect::<Vec<_>>();
        if total > listed.len() {
            lines.push(format!("and {} more", total - listed.len()));
        }
        if lines.is_empty() {
            lines.push("no controls at all; use a picture and coordinates".to_owned());
        }
        TendrilError::validation(format!(
            "{what} {done_so_far} Found:\n  {}",
            lines.join("\n  ")
        ))
        .with_code(code)
        .with_detail_entry("wanted", json!(wanted.control))
        .with_detail_entry("actions_done", json!(done))
        .with_detail_entry("action_index", json!(index))
        .with_detail_entry("action_number", json!(index + 1))
        .with_detail_entry(
            "found",
            listed.iter().map(|element| self.shown(element)).collect(),
        )
    }

    /// `button "Save" @k7q2xd at 60,231`
    fn line(&self, element: &ElementDescriptor) -> String {
        let place = element
            .bounds
            .as_ref()
            .and_then(|bounds| point_in(&self.target.bounds, bounds))
            .map_or_else(String::new, |(x, y)| format!(" at {x},{y}"));
        format!(
            "{} \"{}\" {}{place}",
            element.role, element.name, element.id
        )
    }

    fn shown(&self, element: &ElementDescriptor) -> Value {
        let place = element
            .bounds
            .as_ref()
            .and_then(|bounds| point_in(&self.target.bounds, bounds));
        json!({
            "id": element.id,
            "role": element.role,
            "name": element.name,
            "x": place.map(|(x, _)| x),
            "y": place.map(|(_, y)| y),
        })
    }
}

impl Controls<'_> {
    /// The action with its control found on the fresh list, as clicks and keys.
    pub(crate) fn ready(
        &self,
        index: usize,
        action: &InputAction,
    ) -> Result<Vec<InputAction>, TendrilError> {
        let Some(wanted) = Wanted::of(action) else {
            if !changes_nothing(action) {
                self.first_list.take();
            }
            return Ok(vec![action.clone()]);
        };
        let (x, y) = self.locate(&wanted, index)?;
        let click = InputAction::Click {
            button: MouseButton::Left,
            x,
            y,
        };
        let InputAction::Fill { text, .. } = action else {
            return Ok(vec![click]);
        };
        let modifier = if self.adapter.info().platform == PlatformKind::MacOs {
            ModifierKey::Meta
        } else {
            ModifierKey::Ctrl
        };
        let last = if text.is_empty() {
            InputAction::KeyTap {
                key: "backspace".to_owned(),
            }
        } else {
            InputAction::Send { text: text.clone() }
        };
        Ok(vec![
            click,
            InputAction::Hold { modifier },
            InputAction::KeyTap {
                key: "a".to_owned(),
            },
            InputAction::Release { modifier },
            last,
        ])
    }
}

fn changes_nothing(action: &InputAction) -> bool {
    matches!(
        action,
        InputAction::Wait { .. } | InputAction::PointerMove { .. }
    )
}

/// The controls worth listing when none matched, the likeliest first.
fn closest<'a>(
    wanted: &Wanted<'_>,
    elements: &'a [ElementDescriptor],
) -> Vec<&'a ElementDescriptor> {
    let name = plain(wanted.control);
    let likely = |element: &ElementDescriptor| {
        let other = plain(&element.name);
        !name.is_empty() && !other.is_empty() && (other.contains(&name) || name.contains(&other))
    };
    let mut found = elements
        .iter()
        .filter(|element| can_be_worked(&element.role))
        .collect::<Vec<_>>();
    if found.is_empty() {
        found = elements.iter().collect();
    }
    found.sort_by_key(|element| !likely(element));
    found
}

#[cfg(test)]
mod tests {
    use super::{Miss, Wanted, assign_ids, find, point_in};
    use crate::model::{Bounds, ElementDescriptor};

    fn control(role: &str, name: &str, place: (i32, i32, u32, u32)) -> ElementDescriptor {
        ElementDescriptor {
            id: String::new(),
            role: role.to_owned(),
            name: name.to_owned(),
            description: None,
            value: None,
            bounds: Some(Bounds {
                x: place.0,
                y: place.1,
                width: place.2,
                height: place.3,
            }),
            target: None,
            path: Vec::new(),
            actions: Vec::new(),
            app_name: None,
            process_id: None,
        }
    }

    fn listed(mut elements: Vec<ElementDescriptor>) -> Vec<ElementDescriptor> {
        assign_ids(&mut elements);
        elements
    }

    fn wanted<'a>(control: &'a str, kind: Option<&'a str>) -> Wanted<'a> {
        Wanted { control, kind }
    }

    fn form() -> Vec<ElementDescriptor> {
        listed(vec![
            control("frame", "Save", (0, 0, 500, 400)),
            control("label", "Title", (10, 10, 50, 20)),
            control("text", "Title", (70, 10, 200, 20)),
            control("push_button", "Save", (10, 50, 60, 20)),
        ])
    }

    #[test]
    fn an_id_follows_its_control_when_the_list_shifts() {
        let before = form();
        let mut after = form();
        after.insert(3, control("push_button", "Delete", (10, 50, 60, 20)));
        after[4].bounds.as_mut().expect("bounds").y = 80;
        for element in &mut after {
            element.id.clear();
        }
        let after = listed(after);

        let save = find(&wanted(&before[3].id, None), &after)
            .ok()
            .expect("Save");
        assert_eq!(save.name, "Save");
        assert_eq!(save.bounds.as_ref().expect("bounds").y, 80);
    }

    #[test]
    fn an_id_is_refused_when_its_control_has_changed() {
        let before = form();
        let mut after = form();
        after[3].name = "Delete".to_owned();
        after[3].id.clear();
        let after = listed(after);
        assert!(matches!(
            find(&wanted(&before[3].id, None), &after),
            Err(Miss::Changed)
        ));
    }

    #[test]
    fn the_id_of_one_of_several_alike_is_refused_when_their_number_changes() {
        let row = |y| control("push_button", "Delete", (10, y, 60, 20));
        let three = listed(vec![row(10), row(40), row(70)]);
        assert_ne!(three[0].id, three[1].id);
        assert!(find(&wanted(&three[1].id, None), &three).is_ok());
        let two = listed(vec![row(10), row(40)]);
        assert!(matches!(
            find(&wanted(&three[1].id, None), &two),
            Err(Miss::Changed)
        ));
    }

    #[test]
    fn a_name_finds_the_control_and_not_its_label_or_window() {
        let form = form();
        let found = |name, kind| {
            find(&wanted(name, kind), &form)
                .ok()
                .map(|one| &one.role[..])
        };
        assert_eq!(found("Save", None), Some("push_button"));
        assert_eq!(found("Title", None), Some("text"));
        assert_eq!(found("title:", None), Some("text"));
        assert_eq!(found("Title", Some("label")), Some("label"));
        assert_eq!(found("Title", Some("field")), Some("text"));
        assert_eq!(found("Save", Some("field")), None);
        assert_eq!(found("Sav", None), None);
    }

    #[test]
    fn two_of_a_name_are_both_given_back() {
        let mut form = form();
        form.push(control("push_button", "Save", (200, 300, 60, 20)));
        let Err(Miss::Several(both)) = find(&wanted("Save", None), &form) else {
            panic!("two controls are called Save");
        };
        assert_eq!(both.len(), 2);
    }

    #[test]
    fn a_control_inside_another_of_the_same_name_is_the_one() {
        let nested = listed(vec![
            control("list_item", "Inbox", (0, 0, 200, 30)),
            control("link", "Inbox", (10, 5, 60, 20)),
        ]);
        assert_eq!(
            find(&wanted("Inbox", None), &nested)
                .ok()
                .map(|one| &one.role[..]),
            Some("link")
        );
    }

    #[test]
    fn a_click_lands_on_the_part_that_can_be_seen() {
        let window = Bounds {
            x: 100,
            y: 100,
            width: 400,
            height: 300,
        };
        let at = |x, y, width, height| {
            point_in(
                &window,
                &Bounds {
                    x,
                    y,
                    width,
                    height,
                },
            )
        };
        assert_eq!(at(110, 110, 20, 20), Some((20, 20)));
        assert_eq!(at(110, 380, 20, 100), Some((20, 290)));
        assert_eq!(at(110, 420, 20, 20), None);
    }
}
