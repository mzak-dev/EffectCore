use std::fmt;

use crate::event::{KeyEvent, Modifiers};

/// Name of something the user can do, such as `editor::Copy`.
///
/// Elements handle actions with [`InteractiveElement::on_action`](crate::InteractiveElement::on_action); keys, menus
/// and the command palette trigger them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Action(pub &'static str);

/// A key with modifiers, written like `cmd-shift-p`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Keystroke {
    /// Lowercase character or key name.
    pub key: String,
    /// Modifier keys.
    pub modifiers: Modifiers,
}

impl Keystroke {
    /// Parses text such as `cmd-shift-p`; `None` when there is no key or an unknown modifier.
    pub fn parse(text: &str) -> Option<Self> {
        // The minus key itself is written as a trailing dash: `cmd--`.
        let (modifiers, key) = match text.strip_suffix('-') {
            Some(rest) => (rest.strip_suffix('-').unwrap_or(rest), "-"),
            None => text.rsplit_once('-').unwrap_or(("", text)),
        };
        let mut result = Self {
            key: key.to_lowercase(),
            modifiers: Modifiers::default(),
        };
        for modifier in modifiers.split('-').filter(|part| !part.is_empty()) {
            match modifier {
                "cmd" => result.modifiers.command = true,
                "ctrl" => result.modifiers.control = true,
                "alt" => result.modifiers.alt = true,
                "shift" => result.modifiers.shift = true,
                _ => return None,
            }
        }
        (!key.is_empty()).then_some(result)
    }

    /// Parses keys pressed in turn, such as `cmd-k cmd-s`; `None` when one of them is wrong or there is none.
    pub fn parse_all(text: &str) -> Option<Vec<Self>> {
        let keys: Option<Vec<Self>> = text.split_whitespace().map(Self::parse).collect();
        keys.filter(|keys| !keys.is_empty())
    }

    /// The text that [`parse`](Self::parse) understands.
    pub fn to_text(&self) -> String {
        let Modifiers {
            control,
            command,
            alt,
            shift,
        } = self.modifiers;
        let held = [(control, "ctrl-"), (command, "cmd-"), (alt, "alt-"), (shift, "shift-")];
        let mut text: String = held.iter().filter(|(held, _)| *held).map(|(_, name)| *name).collect();
        text.push_str(&self.key);
        text
    }

    /// The keystroke of a key press.
    pub fn from_event(event: &KeyEvent) -> Self {
        Self {
            key: event.key.clone(),
            modifiers: event.modifiers,
        }
    }
}

impl fmt::Display for Keystroke {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mac = crate::platform::is_mac();
        let symbols = if mac {
            ["⌃", "⌥", "⇧", "⌘"]
        } else {
            ["Super+", "Alt+", "Shift+", "Ctrl+"]
        };
        let held = [
            self.modifiers.control,
            self.modifiers.alt,
            self.modifiers.shift,
            self.modifiers.command,
        ];
        for (symbol, _) in symbols.iter().zip(held).filter(|(_, held)| *held) {
            f.write_str(symbol)?;
        }
        match self.key.as_str() {
            "enter" => f.write_str("↩"),
            "escape" => f.write_str("⎋"),
            "tab" => f.write_str("⇥"),
            "backspace" => f.write_str("⌫"),
            "delete" => f.write_str("⌦"),
            "up" => f.write_str("↑"),
            "down" => f.write_str("↓"),
            "left" => f.write_str("←"),
            "right" => f.write_str("→"),
            "space" => f.write_str("␣"),
            key => f.write_str(&key.to_uppercase()),
        }
    }
}

/// Keys that trigger an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyBinding {
    /// One keystroke, or several pressed in turn.
    pub keys: Vec<Keystroke>,
    /// What they trigger.
    pub action: Action,
    /// Key context that has to surround the focused element; `None` works everywhere.
    pub context: Option<&'static str>,
}

impl KeyBinding {
    /// Creates a binding from text such as `cmd-k cmd-s`.
    ///
    /// Invalid keys are reported in the log and give a binding that never matches.
    pub fn new(keys: &str, action: Action, context: Option<&'static str>) -> Self {
        let parsed = Keystroke::parse_all(keys);
        if parsed.is_none() {
            tracing::error!(keys, action = action.0, "invalid key binding");
        }
        Self {
            keys: parsed.unwrap_or_default(),
            action,
            context,
        }
    }
}

/// Result of looking up pressed keys.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Match {
    None,
    /// The keys are the beginning of a longer binding.
    Prefix,
    /// Candidates, best first.
    Actions(Vec<Action>),
}

/// All key bindings; later ones win over earlier ones.
#[derive(Debug, Default)]
pub(crate) struct Keymap {
    bindings: Vec<KeyBinding>,
}

impl Keymap {
    pub(crate) fn add(&mut self, bindings: impl IntoIterator<Item = KeyBinding>) {
        self.bindings.extend(bindings);
    }

    /// `contexts` go from the root of the window to the focused element.
    pub(crate) fn find(&self, pressed: &[Keystroke], contexts: &[&'static str]) -> Match {
        let mut found: Vec<(usize, Action)> = Vec::new();
        // Depth of the innermost longer binding that starts with these keys.
        let mut prefix: Option<usize> = None;
        for binding in self.bindings.iter().rev() {
            let depth = match binding.context {
                None => 0,
                Some(context) => match contexts.iter().rposition(|name| *name == context) {
                    Some(position) => position + 1,
                    None => continue,
                },
            };
            if binding.keys == pressed {
                found.push((depth, binding.action));
            } else if binding.keys.starts_with(pressed) {
                prefix = prefix.max(Some(depth));
            }
        }
        // `cmd-k` of a terminal must not wait for a `cmd-k cmd-s` that works everywhere.
        let innermost = found.iter().map(|(depth, _)| *depth).max();
        if prefix.is_some() && prefix >= innermost {
            return Match::Prefix;
        }
        if found.is_empty() {
            return Match::None;
        }
        // Stable, so among equally deep contexts the latest binding stays first.
        found.sort_by_key(|(depth, _)| std::cmp::Reverse(*depth));
        Match::Actions(found.into_iter().map(|(_, action)| action).collect())
    }

    /// The most recent binding of an action, for showing in menus.
    pub(crate) fn keys_for(&self, action: Action) -> Option<&[Keystroke]> {
        self.bindings
            .iter()
            .rev()
            .find(|binding| binding.action == action && !binding.keys.is_empty())
            .map(|binding| binding.keys.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVE: Action = Action("save");
    const COPY: Action = Action("copy");

    fn key(text: &str) -> Keystroke {
        Keystroke::parse(text).expect("valid")
    }

    #[test]
    fn keystrokes_parse() {
        assert_eq!(key("cmd--").key, "-");
        assert!(key("cmd--").modifiers.command);
        assert_eq!(key("-").key, "-");
        assert!(key("ctrl-shift-Tab").modifiers.shift);
        assert_eq!(key("ctrl-shift-Tab").key, "tab");
        assert_eq!(Keystroke::parse("foo-a"), None);
    }

    #[test]
    fn deeper_context_and_later_binding_win() {
        let mut keymap = Keymap::default();
        keymap.add([
            KeyBinding::new("cmd-c", COPY, Some("editor")),
            KeyBinding::new("cmd-c", SAVE, None),
            KeyBinding::new("cmd-k cmd-s", SAVE, None),
        ]);
        assert_eq!(
            keymap.find(&[key("cmd-c")], &["root", "editor"]),
            Match::Actions(vec![COPY, SAVE])
        );
        assert_eq!(keymap.find(&[key("cmd-c")], &["root"]), Match::Actions(vec![SAVE]));
        assert_eq!(keymap.find(&[key("cmd-k")], &[]), Match::Prefix);
        assert_eq!(
            keymap.find(&[key("cmd-k"), key("cmd-s")], &[]),
            Match::Actions(vec![SAVE])
        );
        assert_eq!(keymap.find(&[key("x")], &[]), Match::None);
    }

    #[test]
    fn an_inner_key_does_not_wait_for_an_outer_sequence() {
        let mut keymap = Keymap::default();
        keymap.add([
            KeyBinding::new("cmd-k", COPY, Some("terminal")),
            KeyBinding::new("cmd-k cmd-s", SAVE, None),
        ]);
        assert_eq!(
            keymap.find(&[key("cmd-k")], &["root", "terminal"]),
            Match::Actions(vec![COPY])
        );
        assert_eq!(keymap.find(&[key("cmd-k")], &["root"]), Match::Prefix);
    }

    #[test]
    fn keystrokes_are_written_as_they_are_read() {
        for text in ["cmd--", "-", "ctrl-cmd-alt-shift-a", "alt-shift-down", "f12"] {
            assert_eq!(key(text).to_text(), text);
        }
        assert_eq!(Keystroke::parse_all("cmd-k cmd-s").map(|keys| keys.len()), Some(2));
        assert_eq!(Keystroke::parse_all(" "), None);
    }
}
