//! Suggestions for the word being typed in the chat input: emotes, mentions,
//! and commands.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use gpui_kit::SharedString;

use crate::command::Command;
use crate::emote::Emote;

/// How many suggestions are offered at most.
const LIMIT: usize = 25;

#[derive(Clone)]
pub enum Suggestion {
    Command(&'static Command),
    Emote(Arc<Emote>),
    User { login: String, name: SharedString },
}

impl Suggestion {
    /// What a query is matched against.
    fn key(&self) -> &str {
        match self {
            Self::Command(command) => command.name,
            Self::Emote(emote) => &emote.display_name,
            Self::User { login, .. } => login,
        }
    }

    /// What it completes to, minus a mention's `@`.
    pub fn value(&self) -> String {
        match self {
            Self::Command(command) => format!("/{}", command.name),
            Self::Emote(emote) => emote.display_name.clone(),
            // Localized names can't be typed, so they're mentioned by login,
            // as Twitch does
            Self::User { login, name } if !name.eq_ignore_ascii_case(login) => login.clone(),
            Self::User { name, .. } => name.to_string(),
        }
    }

    fn text(&self) -> String {
        match self {
            Self::User { .. } => format!("@{}", self.value()),
            _ => self.value(),
        }
    }
}

/// Everything that can be suggested in a chat.
#[derive(Default)]
pub struct Sources {
    pub commands: Vec<Suggestion>,
    pub emotes: Vec<Suggestion>,
    pub users: Vec<Suggestion>,
}

impl Sources {
    fn for_trigger(&self, trigger: char) -> Option<&[Suggestion]> {
        match trigger {
            '/' => Some(&self.commands),
            ':' => Some(&self.emotes),
            '@' => Some(&self.users),
            _ => None,
        }
    }
}

/// Replacing `range` with `text` applies a completion.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
}

/// The suggestions for a word that starts with `@`, `:`, or `/` (only at
/// the start of the message), shown while it's being typed.
pub struct Menu {
    /// The word being typed, trigger included.
    pub word: Range<usize>,
    pub suggestions: Vec<Suggestion>,
}

impl Menu {
    pub fn accept(&self, index: usize) -> Edit {
        Edit {
            range: self.word.clone(),
            text: format!("{} ", self.suggestions[index].text()),
        }
    }
}

pub fn menu(text: &str, caret: usize, sources: &Sources) -> Option<Menu> {
    let word = word_before(text, caret);
    let mut chars = text[word.clone()].chars();
    let trigger = chars.next()?;
    let query = chars.as_str();

    if trigger == '/' && word.start != 0 {
        return None;
    }

    let suggestions = search(sources.for_trigger(trigger)?, query, false);

    (!suggestions.is_empty()).then_some(Menu { word, suggestions })
}

/// Completes the word before the caret with Tab, cycling through the
/// suggestions on each press after.
#[derive(Default)]
pub struct Completer {
    suggestions: Vec<Suggestion>,
    current: usize,
    /// Where the word being completed starts.
    start: usize,
    /// Where the inserted suggestion and its trailing space end, while cycling.
    end: Option<usize>,
}

impl Completer {
    pub fn tab(&mut self, text: &str, caret: usize, back: bool, sources: &Sources) -> Option<Edit> {
        if self.suggestions.is_empty() {
            // Not in the middle of a word
            if text[caret..].starts_with(|c: char| !c.is_whitespace()) {
                return None;
            }

            let word = word_before(text, caret);

            self.start = word.start;
            self.end = None;
            self.current = 0;
            self.suggestions = tab_suggestions(&text[word], sources);
        } else {
            let count = self.suggestions.len();
            self.current = if back {
                (self.current + count - 1) % count
            } else {
                (self.current + 1) % count
            };
        }

        let suggestion = self.suggestions.get(self.current)?;
        let mut end = self.end.unwrap_or(caret);

        // Takes the space after the word too, so cycling doesn't add more
        end += text[end..].len() - text[end..].trim_start().len();

        let text = format!("{} ", suggestion.text());
        self.end = Some(self.start + text.len());

        Some(Edit {
            range: self.start..end,
            text,
        })
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

fn tab_suggestions(word: &str, sources: &Sources) -> Vec<Suggestion> {
    let mut chars = word.chars();

    if let Some(source) = chars
        .next()
        .and_then(|trigger| sources.for_trigger(trigger))
    {
        return search(source, chars.as_str(), false);
    }

    let emotes = search(&sources.emotes, word, true);
    let names: HashSet<String> = emotes.iter().map(Suggestion::value).collect();
    let users = search(&sources.users, word, true)
        .into_iter()
        .filter(|user| !names.contains(&user.value()));

    emotes.into_iter().chain(users).collect()
}

/// Ranks exact matches over prefixes, then substrings unless `prefix_only`.
fn search(candidates: &[Suggestion], query: &str, prefix_only: bool) -> Vec<Suggestion> {
    if query.is_empty() {
        return Vec::new();
    }

    let query = query.to_lowercase();
    let mut seen = HashSet::new();

    let mut matches: Vec<(u8, &Suggestion)> = candidates
        .iter()
        .filter(|candidate| seen.insert(candidate.key()))
        .filter_map(|candidate| {
            let key = candidate.key().to_lowercase();

            let rank = if key == query {
                0
            } else if key.starts_with(&query) {
                1
            } else if !prefix_only && key.contains(&query) {
                2
            } else {
                return None;
            };

            Some((rank, candidate))
        })
        .collect();

    matches.sort_by(|(a_rank, a), (b_rank, b)| {
        a_rank
            .cmp(b_rank)
            .then_with(|| compare_names(a.key(), b.key()))
    });

    matches
        .into_iter()
        .take(LIMIT)
        .map(|(_, candidate)| candidate.clone())
        .collect()
}

/// Case-insensitive first, like `localeCompare`, so `kappa` and `Kappa` sit
/// together.
fn compare_names(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// The run of non-whitespace that ends at `caret`.
fn word_before(text: &str, caret: usize) -> Range<usize> {
    let start = text[..caret].rfind(char::is_whitespace).map_or(0, |index| {
        index + text[index..].chars().next().map_or(1, char::len_utf8)
    });

    start..caret
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Completer, Edit, Sources, Suggestion, menu};
    use crate::command::COMMANDS;
    use crate::emote::Emote;

    fn sources() -> Sources {
        let emote = |name: &str| Suggestion::Emote(Arc::new(Emote::twitch(name, name)));
        let user = |login: &str, name: &str| Suggestion::User {
            login: login.into(),
            name: name.to_owned().into(),
        };

        Sources {
            commands: COMMANDS.iter().map(Suggestion::Command).collect(),
            // Kappa twice, as the user's own and a channel emote
            emotes: vec![emote("Kappa"), emote("Kappa"), emote("KappaPride")],
            users: vec![user("alice", "アリス"), user("kappaking", "KappaKing")],
        }
    }

    /// Types `text` with the caret at `|`, or the end.
    struct Input {
        text: String,
        caret: usize,
        completer: Completer,
        sources: Sources,
    }

    impl Input {
        fn new(text: &str) -> Self {
            let caret = text.find('|').unwrap_or(text.len());

            Self {
                text: text.replace('|', ""),
                caret,
                completer: Completer::default(),
                sources: sources(),
            }
        }

        fn tab(&mut self, back: bool) -> &str {
            if let Some(edit) = self
                .completer
                .tab(&self.text, self.caret, back, &self.sources)
            {
                self.apply(edit);
            }

            &self.text
        }

        fn apply(&mut self, Edit { range, text }: Edit) {
            self.caret = range.start + text.len();
            self.text.replace_range(range, &text);
        }
    }

    #[test]
    fn replaces_the_inserted_suggestion_when_cycling() {
        let mut input = Input::new("hi Kap");

        assert_eq!(input.tab(false), "hi Kappa ");
        assert_eq!(input.tab(false), "hi KappaPride ");
        assert_eq!(input.tab(true), "hi Kappa ");
    }

    #[test]
    fn keeps_the_text_after_the_cursor_when_cycling() {
        let mut input = Input::new("Kap| world");

        assert_eq!(input.tab(false), "Kappa world");
        assert_eq!(input.tab(false), "KappaPride world");
    }

    #[test]
    fn suggests_each_name_once() {
        let mut input = Input::new("Kap");
        input.tab(false);

        let values: Vec<String> = input
            .completer
            .suggestions
            .iter()
            .map(Suggestion::value)
            .collect();
        assert_eq!(values, ["Kappa", "KappaPride", "KappaKing"]);
    }

    #[test]
    fn mentions_users_with_localized_names_by_login() {
        assert_eq!(Input::new("hey @ali").tab(false), "hey @alice ");
        assert_eq!(Input::new("hey @kappak").tab(false), "hey @KappaKing ");
    }

    #[test]
    fn completes_the_word_after_another_one() {
        assert_eq!(Input::new("hi Kappa Kap").tab(false), "hi Kappa Kappa ");
    }

    #[test]
    fn does_nothing_in_the_middle_of_a_word() {
        assert_eq!(Input::new("Ka|ppa").tab(false), "Kappa");
    }

    #[test]
    fn tab_completes_prefixes_but_the_menu_also_finds_substrings() {
        assert_eq!(Input::new("ride").tab(false), "ride");

        let sources = sources();
        let menu = menu(":ride", 5, &sources).unwrap();
        assert_eq!(menu.suggestions[0].value(), "KappaPride");
    }

    #[test]
    fn does_nothing_without_a_match() {
        assert_eq!(Input::new("hi zzz").tab(false), "hi zzz");
    }

    #[test]
    fn opens_the_menu_for_a_typed_trigger() {
        let sources = sources();
        let values = |text: &str| {
            menu(text, text.len(), &sources).map(|menu| {
                menu.suggestions
                    .iter()
                    .map(Suggestion::value)
                    .collect::<Vec<_>>()
            })
        };

        assert_eq!(values("/jo").unwrap(), ["/join"]);
        assert_eq!(values("hey :ppa").unwrap(), ["Kappa", "KappaPride"]);
        assert_eq!(values("@ali").unwrap(), ["alice"]);

        // Commands only start a message, and a bare trigger has no query
        assert!(values("hi /jo").is_none());
        assert!(values("hi @").is_none());
    }

    #[test]
    fn accepting_from_the_menu_replaces_the_word() {
        let sources = sources();
        let menu = menu("hi :Kappa| there", 9, &sources).unwrap();

        assert_eq!(
            menu.accept(1),
            Edit {
                range: 3..9,
                text: "KappaPride ".into()
            }
        );
    }
}
