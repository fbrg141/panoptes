//! The keyboard cheatsheet: every shortcut the app responds to, in one place so
//! the key bindings and the cheatsheet never drift apart.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutEntry {
    pub label: &'static str,
    pub keys: &'static [&'static str],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutGroup {
    pub label: &'static str,
    pub entries: Vec<ShortcutEntry>,
}

const fn entry(label: &'static str, keys: &'static [&'static str]) -> ShortcutEntry {
    ShortcutEntry { label, keys }
}

/// Every shortcut the app responds to, as the cheatsheet shows it.
///
/// `turn_undo` is that flag's resolved value. A step that is switched off
/// answers no key, so the cheatsheet does not advertise its row: a list that
/// named a shortcut the app ignores would be a new thing on screen for a step
/// that changes nothing.
pub fn shortcut_groups(turn_undo: bool) -> Vec<ShortcutGroup> {
    vec![
        ShortcutGroup {
            label: "Panoptes",
            entries: panoptes_entries(turn_undo),
        },
        ShortcutGroup {
            label: "Composer",
            entries: vec![
                entry("Send the message", &["↵"]),
                entry("New line", &["⇧", "↵"]),
                entry("Queue for after the run", &["⌥", "↵"]),
                entry("Stop the agent", &["Esc"]),
                entry("Mention a file", &["@"]),
                entry("Choose the model", &["⌘", "M"]),
                entry("Cycle the thinking level", &["⇧", "Tab"]),
            ],
        },
        ShortcutGroup {
            label: "Reading",
            entries: vec![
                entry("Jump to the latest output", &["⌘", "↓"]),
                entry("Review: next/previous file", &["J/K"]),
                entry("Review: next/previous hunk", &["N/P"]),
                entry("Close review", &["Esc"]),
            ],
        },
        ShortcutGroup {
            label: "Zoom",
            entries: vec![
                entry("Zoom in or out", &["⌘", "+/−"]),
                entry("Reset the zoom", &["⌘", "0"]),
            ],
        },
        ShortcutGroup {
            label: "Window",
            entries: vec![
                entry("Close the window, which quits", &["⌘", "W"]),
                entry("Hide Panoptes", &["⌘", "H"]),
                entry("Hide other apps", &["⌥", "⌘", "H"]),
                entry("Quit Panoptes", &["⌘", "Q"]),
            ],
        },
    ]
}

/// The window's own shortcuts, with the rows of the steps that are switched on.
fn panoptes_entries(turn_undo: bool) -> Vec<ShortcutEntry> {
    let mut entries = vec![
        entry("Search projects, lanes and sessions", &["⌘", "P"]),
        entry("New lane", &["⌘", "T"]),
        entry("New session in current lane", &["⌘", "⇧", "N"]),
        entry("Add a project", &["⌘", "N"]),
        entry("Split pane vertically (side by side)", &["⌘/Ctrl", "D"]),
        entry("Split pane horizontally (stacked)", &["⌘/Ctrl", "⇧", "D"]),
        entry("Review changes in current lane", &["Ctrl", "⇧", "R"]),
    ];
    if turn_undo {
        entries.push(entry("Put back the turn just undone", &["⌘", "Z"]));
    }
    entries.extend([
        entry("Keyboard shortcuts", &["⌘", "/"]),
        entry("Feature flags (Labs)", &["⌘", "K"]),
    ]);
    entries
}

/// The cheatsheet narrowed to `query`: an entry stays when its label or its
/// group's name contains every word typed, and groups left empty drop out.
pub fn filter_shortcuts(groups: Vec<ShortcutGroup>, query: &str) -> Vec<ShortcutGroup> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return groups;
    }
    groups
        .into_iter()
        .map(|group| ShortcutGroup {
            entries: group
                .entries
                .into_iter()
                .filter(|entry| {
                    let text = format!("{} {}", group.label, entry.label).to_lowercase();
                    words.iter().all(|word| text.contains(word))
                })
                .collect(),
            ..group
        })
        .filter(|group| !group.entries.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cheatsheet as the window shows it with every step switched on.
    fn groups() -> Vec<ShortcutGroup> {
        shortcut_groups(true)
    }

    /// Every row the cheatsheet lists, by label, in order.
    fn labels(groups: Vec<ShortcutGroup>) -> Vec<String> {
        groups
            .into_iter()
            .flat_map(|group| {
                group
                    .entries
                    .into_iter()
                    .map(|entry| entry.label.to_string())
            })
            .collect()
    }

    #[test]
    fn an_empty_query_keeps_everything() {
        assert_eq!(filter_shortcuts(groups(), "  "), groups());
    }

    #[test]
    fn every_word_matches_the_entry_or_its_group_and_empty_groups_drop() {
        let found = filter_shortcuts(groups(), "composer QUEUE");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].entries[0].label, "Queue for after the run");
        let split = filter_shortcuts(groups(), "split pane");
        assert_eq!(split[0].entries.len(), 2);
        assert!(filter_shortcuts(groups(), "nothing like this").is_empty());
    }

    /// ⌘K opens the settings panel on Labs, where the revamp's flags are
    /// switched (`cmd-k` in `views/shortcuts.rs`). This pins the cheatsheet
    /// entry; change both together.
    #[test]
    fn the_feature_flags_are_a_keyboard_shortcut_away() {
        let found = filter_shortcuts(groups(), "flags labs");
        assert_eq!(found.len(), 1);
        let entry = &found[0].entries[0];
        assert_eq!(entry.label, "Feature flags (Labs)");
        assert_eq!(entry.keys, &["⌘", "K"]);
    }

    /// ⌘Z puts the turn just undone back (`cmd-z` in `views/shortcuts.rs`,
    /// taken by the composer while it holds no draft). This pins the cheatsheet
    /// entry; change both together.
    #[test]
    fn the_last_undo_is_a_keyboard_shortcut_away() {
        let found = filter_shortcuts(groups(), "undone");
        assert_eq!(found.len(), 1);
        let entry = &found[0].entries[0];
        assert_eq!(entry.label, "Put back the turn just undone");
        assert_eq!(entry.keys, &["⌘", "Z"]);
    }

    /// The row is listed only while single-turn undo is switched on. With the
    /// flag off the key answers nothing, so a cheatsheet that named it would be
    /// new text on screen for a step that changes nothing.
    #[test]
    fn the_undo_shortcut_is_listed_only_with_its_flag_on() {
        let without_undo = "Put back the turn just undone";
        let off = labels(shortcut_groups(false));
        assert!(!off.contains(&without_undo.to_string()), "{off:?}");
        let on = labels(shortcut_groups(true));
        assert!(on.contains(&without_undo.to_string()), "{on:?}");

        // The flag removes its own row and touches nothing else, in place:
        // no other shortcut moves or drops out.
        assert_eq!(on.len(), off.len() + 1);
        let others: Vec<String> = on
            .iter()
            .filter(|label| *label != without_undo)
            .cloned()
            .collect();
        assert_eq!(others, off);
        assert_eq!(on[7], without_undo, "the row sits with the window's own");

        // A search for it finds nothing with the flag off, so the panel that
        // filters the list cannot show it by another path.
        assert!(filter_shortcuts(shortcut_groups(false), "undone").is_empty());
        assert_eq!(filter_shortcuts(shortcut_groups(true), "undone").len(), 1);
    }

    /// The composer offers the model menu on ⌘M (`cmd-m` in
    /// `views/composer.rs`), and the cheatsheet is where a user would learn
    /// that. This pins the entry; change both together.
    #[test]
    fn the_composer_offers_its_model_menu() {
        let found = filter_shortcuts(groups(), "composer model");
        assert_eq!(found.len(), 1);
        let entry = &found[0].entries[0];
        assert_eq!(entry.label, "Choose the model");
        assert_eq!(entry.keys, &["⌘", "M"]);
    }
}
