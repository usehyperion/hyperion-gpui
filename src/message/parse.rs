use std::ops::Range;
use std::sync::Arc;

use url::Url;

use crate::cheermote::{Cheermote, CheermoteTier};
use crate::emote::Emote;
use crate::irc;

/// What the words of a message resolve against.
pub trait Resolver {
    /// The emote `name` stands for, preferring the author's personal emotes,
    /// then global emotes, then the channel's.
    fn emote(&self, name: &str) -> Option<Arc<Emote>>;

    /// The channel's cheermote with `prefix`, given in lowercase.
    fn cheermote(&self, prefix: &str) -> Option<&Cheermote>;
}

/// A part of a message's text.
pub struct Fragment<'a> {
    pub text: &'a str,
    /// Whether AutoMod caught this part.
    pub marked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// Where the node is in the message's text, in bytes.
    pub range: Range<usize>,
    pub value: String,
    pub marked: bool,
    pub kind: NodeKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
    Text,
    Link(Url),
    Mention {
        /// In lowercase, without the `@`.
        login: String,
    },
    Cheer {
        prefix: String,
        bits: u64,
        tier: CheermoteTier,
    },
    Emote {
        emote: Arc<Emote>,
        /// Zero-width emotes drawn on top of it.
        layers: Vec<Arc<Emote>>,
    },
}

/// Splits a message into nodes. `twitch_emotes` are the emotes Twitch found
/// in it, which are matched to words in order.
pub fn parse(
    fragments: &[Fragment],
    twitch_emotes: &[irc::Emote],
    resolver: &impl Resolver,
) -> Vec<Node> {
    let mut twitch_emotes: Vec<&irc::Emote> = twitch_emotes.iter().collect();
    let mut nodes = Vec::new();
    let mut offset = 0;

    for fragment in fragments {
        for (start, word) in runs(fragment.text) {
            let start = offset + start;

            nodes.push(Node {
                range: start..start + word.len(),
                value: word.to_owned(),
                marked: fragment.marked,
                kind: classify(word, &mut twitch_emotes, resolver),
            });
        }

        offset += fragment.text.len();
    }

    fold(nodes)
}

/// Splits `text` into runs of whitespace and runs of everything else, along
/// with where they start.
fn runs(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut start = 0;

    std::iter::from_fn(move || {
        let rest = &text[start..];
        let space = rest.chars().next()?.is_whitespace();
        let len = rest
            .find(|c: char| c.is_whitespace() != space)
            .unwrap_or(rest.len());

        let run = (start, &rest[..len]);
        start += len;

        Some(run)
    })
}

fn classify(
    word: &str,
    twitch_emotes: &mut Vec<&irc::Emote>,
    resolver: &impl Resolver,
) -> NodeKind {
    if word.starts_with(char::is_whitespace) {
        return NodeKind::Text;
    }

    if let Some(url) = link(word) {
        return NodeKind::Link(url);
    }

    if let Some(login) = mention(word) {
        return NodeKind::Mention { login };
    }

    if let Some(cheer) = cheer(word, resolver) {
        return cheer;
    }

    if let Some(index) = twitch_emotes.iter().position(|emote| emote.code == word) {
        let emote = twitch_emotes.remove(index);

        return NodeKind::Emote {
            emote: Arc::new(Emote::twitch(&emote.id, &emote.code)),
            layers: Vec::new(),
        };
    }

    match resolver.emote(word) {
        Some(emote) => NodeKind::Emote {
            emote,
            layers: Vec::new(),
        },
        None => NodeKind::Text,
    }
}

/// Links words whose host has a registrable domain under a known public
/// suffix, so that text like `v1.2` or `e.g.` isn't linked.
fn link(word: &str) -> Option<Url> {
    if !word.contains(['.', '\u{3002}', '\u{ff0e}', '\u{ff61}']) {
        return None;
    }

    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| {
            word.get(..scheme.len())
                .filter(|start| start.eq_ignore_ascii_case(scheme))
                .map(|_| &word[scheme.len()..])
        })
        .unwrap_or(word);

    let rest = rest.strip_suffix('.').unwrap_or(rest);
    let url = Url::parse(&format!("https://{rest}")).ok()?;
    let domain = psl::domain(url.host_str()?.as_bytes())?;

    domain.suffix().is_known().then_some(url)
}

fn mention(word: &str) -> Option<String> {
    let login = word.strip_prefix('@')?;

    let valid = (4..=25).contains(&login.len())
        && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');

    valid.then(|| login.to_ascii_lowercase())
}

fn cheer(word: &str, resolver: &impl Resolver) -> Option<NodeKind> {
    let prefix = word.trim_end_matches(|c: char| c.is_ascii_digit());

    if prefix.is_empty() || prefix.len() == word.len() {
        return None;
    }

    let cheermote = resolver.cheermote(&prefix.to_lowercase())?;
    let bits: u64 = word[prefix.len()..].parse().ok()?;

    // Amounts below the lowest tier are shown as typed
    let tier = cheermote
        .tiers
        .iter()
        .filter(|tier| bits >= tier.bits)
        .max_by_key(|tier| tier.bits)?;

    (bits > 0).then(|| NodeKind::Cheer {
        prefix: cheermote.prefix.clone(),
        bits,
        tier: tier.clone(),
    })
}

/// Layers zero-width emotes onto the emote before them and merges adjacent
/// text.
fn fold(nodes: Vec<Node>) -> Vec<Node> {
    let mut merged: Vec<Node> = Vec::with_capacity(nodes.len());

    for node in nodes {
        if let NodeKind::Emote { emote, .. } = &node.kind
            && emote.zero_width
            && let Some(layers) = preceding_emote_layers(&mut merged)
        {
            layers.push(Arc::clone(emote));
            continue;
        }

        if let Some(prev) = merged.last_mut()
            && prev.kind == NodeKind::Text
            && node.kind == NodeKind::Text
            && prev.marked == node.marked
        {
            prev.range.end = node.range.end;
            prev.value.push_str(&node.value);
            continue;
        }

        merged.push(node);
    }

    merged
}

/// The layers of the last emote in `nodes`, unless something other than
/// whitespace comes after it.
fn preceding_emote_layers(nodes: &mut [Node]) -> Option<&mut Vec<Arc<Emote>>> {
    let node = nodes
        .iter_mut()
        .rev()
        .find(|node| node.kind != NodeKind::Text || !node.value.trim().is_empty())?;

    match &mut node.kind {
        NodeKind::Emote { layers, .. } => Some(layers),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    struct TestResolver {
        emotes: HashMap<String, Arc<Emote>>,
        cheermotes: HashMap<String, Cheermote>,
    }

    impl Resolver for TestResolver {
        fn emote(&self, name: &str) -> Option<Arc<Emote>> {
            self.emotes.get(name).cloned()
        }

        fn cheermote(&self, prefix: &str) -> Option<&Cheermote> {
            self.cheermotes.get(prefix)
        }
    }

    fn emote(name: &str, zero_width: bool) -> Arc<Emote> {
        Arc::new(Emote {
            provider: "7TV".to_owned(),
            zero_width,
            ..Emote::twitch(name, name)
        })
    }

    fn resolver() -> TestResolver {
        let tier = |bits| CheermoteTier {
            bits,
            color: String::new(),
        };

        TestResolver {
            emotes: HashMap::from([
                ("SoSnowy".to_owned(), emote("SoSnowy", true)),
                ("PepeHands".to_owned(), emote("PepeHands", false)),
            ]),
            cheermotes: HashMap::from([(
                "cheer".to_owned(),
                Cheermote {
                    prefix: "Cheer".to_owned(),
                    tiers: vec![tier(1), tier(100)],
                },
            )]),
        }
    }

    fn parse_text(text: &str) -> Vec<Node> {
        parse_with(text, &[])
    }

    fn parse_with(text: &str, twitch_emotes: &[irc::Emote]) -> Vec<Node> {
        let fragments = [Fragment {
            text,
            marked: false,
        }];

        parse(&fragments, twitch_emotes, &resolver())
    }

    fn kinds(nodes: &[Node]) -> Vec<&'static str> {
        nodes
            .iter()
            .map(|node| match node.kind {
                NodeKind::Text => "text",
                NodeKind::Link(_) => "link",
                NodeKind::Mention { .. } => "mention",
                NodeKind::Cheer { .. } => "cheer",
                NodeKind::Emote { .. } => "emote",
            })
            .collect()
    }

    #[test]
    fn keeps_every_character_of_the_message() {
        let text = "Cheer0 hi Cheer100 SoSnowy  PepeHands example.com. @someone 😀 ｔｅｘｔ";
        let nodes = parse_text(text);

        let rebuilt: String = nodes.iter().map(|node| node.value.as_str()).collect();
        assert_eq!(rebuilt, text);

        for node in &nodes {
            assert_eq!(&text[node.range.clone()], node.value);
        }
    }

    #[test]
    fn matches_repeated_twitch_emotes_in_order() {
        let kappa = |range| irc::Emote {
            id: "25".to_owned(),
            range,
            code: "Kappa".to_owned(),
        };

        let nodes = parse_with("Kappa Kappa", &[kappa(0..5), kappa(6..11)]);
        let ranges: Vec<_> = nodes.iter().map(|node| node.range.clone()).collect();

        assert_eq!(kinds(&nodes), ["emote", "text", "emote"]);
        assert_eq!(ranges, [0..5, 5..6, 6..11]);
    }

    #[test]
    fn uses_each_twitch_emote_once() {
        let kappa = irc::Emote {
            id: "25".to_owned(),
            range: 0..5,
            code: "Kappa".to_owned(),
        };

        assert_eq!(
            kinds(&parse_with("Kappa Kappa", &[kappa])),
            ["emote", "text"]
        );
    }

    #[test]
    fn layers_zero_width_emotes_onto_the_preceding_emote_across_whitespace() {
        let nodes = parse_text("PepeHands  SoSnowy");

        assert_eq!(kinds(&nodes), ["emote", "text"]);
        assert_eq!(
            nodes[0].kind,
            NodeKind::Emote {
                emote: emote("PepeHands", false),
                layers: vec![emote("SoSnowy", true)],
            }
        );
    }

    #[test]
    fn keeps_zero_width_emotes_that_dont_follow_an_emote() {
        let nodes = parse_text("hi SoSnowy");

        assert_eq!(kinds(&nodes), ["text", "emote"]);
        assert_eq!(
            nodes[1].kind,
            NodeKind::Emote {
                emote: emote("SoSnowy", true),
                layers: Vec::new(),
            }
        );
    }

    #[test]
    fn only_picks_the_cheer_tier_the_amount_reaches() {
        let tiers: Vec<u64> = parse_text("Cheer99 Cheer100 Cheer0")
            .into_iter()
            .filter_map(|node| match node.kind {
                NodeKind::Cheer { tier, .. } => Some(tier.bits),
                _ => None,
            })
            .collect();

        assert_eq!(tiers, [1, 100]);
    }

    #[test]
    fn links_domains_without_the_trailing_period() {
        let nodes = parse_text("example.com.");

        let NodeKind::Link(url) = &nodes[0].kind else {
            panic!("expected a link, got {:?}", nodes[0].kind);
        };

        assert_eq!(url.host_str(), Some("example.com"));
    }

    #[test]
    fn links_urls_with_a_scheme_and_path() {
        let nodes = parse_text("HTTPS://twitch.tv/directory");

        let NodeKind::Link(url) = &nodes[0].kind else {
            panic!("expected a link, got {:?}", nodes[0].kind);
        };

        assert_eq!(url.as_str(), "https://twitch.tv/directory");
    }

    #[test]
    fn doesnt_link_text_that_only_contains_periods() {
        assert!(!kinds(&parse_text("wait... v1.2 e.g. 1.2.3.4")).contains(&"link"));
    }

    #[test]
    fn recognizes_mentions_of_the_shortest_and_longest_usernames() {
        let longest = format!("@{}", "a".repeat(25));

        assert_eq!(kinds(&parse_text("@abcd")), ["mention"]);
        assert_eq!(kinds(&parse_text(&longest)), ["mention"]);
        assert_eq!(kinds(&parse_text("@abc")), ["text"]);
    }

    #[test]
    fn offsets_and_marks_the_fragments_automod_caught() {
        let fragments = [
            Fragment {
                text: "you are ",
                marked: false,
            },
            Fragment {
                text: "bad",
                marked: true,
            },
        ];

        let nodes = parse(&fragments, &[], &resolver());
        let summary: Vec<_> = nodes
            .iter()
            .map(|node| (node.value.as_str(), node.range.start, node.marked))
            .collect();

        assert_eq!(summary, [("you are ", 0, false), ("bad", 8, true)]);
    }
}
