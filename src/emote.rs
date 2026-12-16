/// An emote from a provider, attributed to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Emote {
    /// The name of the provider that supplied the emote, e.g. `Twitch`.
    pub provider: String,
    pub id: String,
    /// The name the provider gives the emote.
    pub name: String,
    /// The name users see and type, which is the channel's alias for the emote
    /// if it renamed it.
    pub display_name: String,
    /// The size of the source image in pixels.
    pub width: u32,
    pub height: u32,
    /// The size the emote takes up in a message, which can differ from the
    /// image's.
    pub display_width: u32,
    pub display_height: u32,
    pub sources: Vec<EmoteSource>,
    /// Drawn on top of the emote before it instead of taking up space.
    pub zero_width: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmoteSource {
    pub url: String,
    pub density: f32,
}

impl Emote {
    pub fn twitch(id: &str, name: &str) -> Self {
        Self {
            provider: "Twitch".to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
            display_name: name.to_owned(),
            width: 56,
            height: 56,
            // Twitch serves emotes at 28px for 1.0
            display_width: 28,
            display_height: 28,
            sources: [1, 2, 3]
                .map(|density| EmoteSource {
                    url: format!(
                        "https://static-cdn.jtvnw.net/emoticons/v2/{id}/default/dark/{density}.0"
                    ),
                    density: density as f32,
                })
                .into(),
            zero_width: false,
        }
    }
}
