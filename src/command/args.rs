use std::collections::HashMap;

use anyhow::{Result, bail};

/// A positional argument of a command.
pub struct Arg {
    pub name: &'static str,
    pub kind: ArgKind,
    pub optional: bool,
}

pub enum ArgKind {
    /// A login, with an optional leading `@`.
    User,
    /// One word.
    String,
    /// The rest of the input, spacing included.
    Text,
    Bool {
        default: Option<bool>,
    },
    Duration(DurationArg),
}

pub struct DurationArg {
    /// What the value is in, and what a bare number is read as.
    pub unit: Unit,
    pub min: u64,
    pub max: u64,
    pub default: Option<u64>,
    /// Whether `off` (or `0`) is accepted as zero.
    pub off: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    User(String),
    Text(String),
    Bool(bool),
    Duration(u64),
}

/// The parsed arguments by name. Optional ones that weren't given are missing.
#[derive(Debug, Default, PartialEq)]
pub struct Args(HashMap<&'static str, Value>);

impl Args {
    pub fn text(&self, name: &str) -> Option<&str> {
        match self.0.get(name)? {
            Value::Text(text) | Value::User(text) => Some(text),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Unit {
    Seconds,
    Minutes,
    Hours,
    Days,
    Weeks,
    Months,
}

impl Unit {
    fn parse(suffix: &str) -> Option<Self> {
        Some(match suffix.to_ascii_lowercase().as_str() {
            "s" => Self::Seconds,
            "m" => Self::Minutes,
            "h" => Self::Hours,
            "d" => Self::Days,
            "w" => Self::Weeks,
            "mo" => Self::Months,
            _ => return None,
        })
    }

    fn seconds(self) -> u64 {
        match self {
            Self::Seconds => 1,
            Self::Minutes => 60,
            Self::Hours => 60 * 60,
            Self::Days => 60 * 60 * 24,
            Self::Weeks => 60 * 60 * 24 * 7,
            Self::Months => 60 * 60 * 24 * 30,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Seconds => "second",
            Self::Minutes => "minute",
            Self::Hours => "hour",
            Self::Days => "day",
            Self::Weeks => "week",
            Self::Months => "month",
        }
    }
}

pub fn parse_args(specs: &[Arg], input: &str) -> Result<Args> {
    let tokens: Vec<(usize, &str)> = input
        .split_whitespace()
        .map(|token| (token.as_ptr() as usize - input.as_ptr() as usize, token))
        .collect();

    let mut args = Args::default();
    let mut next = 0;
    // An optional argument that was passed over because its token didn't
    // parse, which the error then blames if nothing after takes the token
    let mut skipped: Option<&Arg> = None;

    for (index, spec) in specs.iter().enumerate() {
        let token = tokens.get(next).copied();
        let last = index == specs.len() - 1;

        let value = match (&spec.kind, token) {
            (ArgKind::Text, token) => {
                next = tokens.len();
                token.map(|(start, _)| Value::Text(input[start..].trim_end().to_owned()))
            }
            (ArgKind::Bool { default }, None) => default.map(Value::Bool),
            (ArgKind::Duration(duration), None) => duration.default.map(Value::Duration),
            (ArgKind::Bool { .. } | ArgKind::Duration(_), Some((_, token))) => {
                let Some(value) = parse_scalar(&spec.kind, token)? else {
                    if let Some(default) = default_of(&spec.kind)
                        && !last
                    {
                        args.0.insert(spec.name, default);
                        skipped.get_or_insert(spec);
                        continue;
                    }

                    bail!(invalid_message(skipped.unwrap_or(spec), token));
                };

                next += 1;
                Some(value)
            }
            (ArgKind::User, Some((_, token))) => {
                next += 1;
                Some(Value::User(token.trim_start_matches('@').to_lowercase()))
            }
            (ArgKind::String, Some((_, token))) => {
                next += 1;
                Some(Value::Text(token.to_owned()))
            }
            (ArgKind::User | ArgKind::String, None) => None,
        };

        skipped = None;

        match value {
            Some(value) => {
                args.0.insert(spec.name, value);
            }
            None if spec.optional => {}
            None => bail!("Missing {} argument.", spec.name),
        }
    }

    Ok(args)
}

fn default_of(kind: &ArgKind) -> Option<Value> {
    match kind {
        ArgKind::Bool { default } => default.map(Value::Bool),
        ArgKind::Duration(duration) => duration.default.map(Value::Duration),
        _ => None,
    }
}

/// Resolves `None` if `token` isn't a value of the kind, and fails if it is
/// but is out of range.
fn parse_scalar(kind: &ArgKind, token: &str) -> Result<Option<Value>> {
    let ArgKind::Duration(spec) = kind else {
        return Ok(parse_bool(token).map(Value::Bool));
    };

    if spec.off && parse_bool(token) == Some(false) {
        return Ok(Some(Value::Duration(0)));
    }

    let Some(value) = parse_duration(token, spec.unit) else {
        return Ok(None);
    };

    let rounded = value.round();

    if spec.off && rounded == 0.0 {
        return Ok(Some(Value::Duration(0)));
    }

    if rounded < spec.min as f64 || rounded > spec.max as f64 {
        bail!(duration_range_message(spec.min, spec.max, spec.unit));
    }

    Ok(Some(Value::Duration(rounded as u64)))
}

pub fn parse_bool(token: &str) -> Option<bool> {
    match token.to_ascii_lowercase().as_str() {
        "true" | "on" => Some(true),
        "false" | "off" => Some(false),
        _ => None,
    }
}

/// Reads a number with an optional unit suffix, such as `90`, `1.5h`, or
/// `2mo`, in `unit`.
pub fn parse_duration(token: &str, unit: Unit) -> Option<f64> {
    let digits = token
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(token.len());
    let (number, suffix) = token.split_at(digits);

    let well_formed = match number.split_once('.') {
        Some((whole, fraction)) => {
            !whole.is_empty() && !fraction.is_empty() && !fraction.contains('.')
        }
        None => !number.is_empty(),
    };

    if !well_formed {
        return None;
    }

    let from = if suffix.is_empty() {
        unit
    } else {
        Unit::parse(suffix)?
    };

    Some(number.parse::<f64>().ok()? * from.seconds() as f64 / unit.seconds() as f64)
}

pub fn duration_range_message(min: u64, max: u64, unit: Unit) -> String {
    let (span, span_unit) = describe(max * unit.seconds());

    let suffix = if span_unit == unit {
        String::new()
    } else {
        format!(" ({})", plural(span, span_unit))
    };

    format!(
        "Duration must be between {} and {}{suffix}.",
        thousands(min),
        plural(max, unit)
    )
}

fn invalid_message(spec: &Arg, token: &str) -> String {
    if let ArgKind::Duration(_) = spec.kind {
        format!(
            "Invalid {} \"{token}\". Use a number with an optional unit, such as 30s, 10m, or 1h.",
            spec.name
        )
    } else {
        "Invalid boolean value. Use 'on/off' or 'true/false'.".to_owned()
    }
}

/// The largest unit that divides `seconds` evenly, e.g. 1209600 as 14 days.
fn describe(seconds: u64) -> (u64, Unit) {
    [Unit::Days, Unit::Hours, Unit::Minutes]
        .into_iter()
        .find(|unit| seconds >= unit.seconds() && seconds.is_multiple_of(unit.seconds()))
        .map_or((seconds, Unit::Seconds), |unit| {
            (seconds / unit.seconds(), unit)
        })
}

fn plural(value: u64, unit: Unit) -> String {
    let s = if value == 1 { "" } else { "s" };
    format!("{} {}{s}", thousands(value), unit.name())
}

fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();

    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }

        out.push(digit);
    }

    out
}

impl Arg {
    pub const fn new(name: &'static str, kind: ArgKind) -> Self {
        Self {
            name,
            kind,
            optional: false,
        }
    }

    pub const fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::{Arg, ArgKind, Args, DurationArg, Unit, Value, parse_args, parse_duration};

    // The argument specs of the old app's moderation commands, which these
    // cases come from

    fn timeout() -> [Arg; 3] {
        [
            Arg::new("user", ArgKind::User),
            Arg::new(
                "duration",
                ArgKind::Duration(DurationArg {
                    unit: Unit::Seconds,
                    min: 1,
                    max: 1_209_600,
                    default: Some(600),
                    off: false,
                }),
            ),
            Arg::new("reason", ArgKind::Text).optional(),
        ]
    }

    fn follower_only() -> [Arg; 2] {
        [
            Arg::new(
                "enabled",
                ArgKind::Bool {
                    default: Some(true),
                },
            ),
            Arg::new(
                "duration",
                ArgKind::Duration(DurationArg {
                    unit: Unit::Minutes,
                    min: 0,
                    max: 129_600,
                    default: Some(0),
                    off: false,
                }),
            ),
        ]
    }

    fn slow() -> [Arg; 1] {
        [Arg::new(
            "duration",
            ArgKind::Duration(DurationArg {
                unit: Unit::Seconds,
                min: 3,
                max: 120,
                default: Some(30),
                off: true,
            }),
        )]
    }

    fn args(values: &[(&'static str, Value)]) -> Args {
        Args(values.iter().cloned().collect())
    }

    fn error(specs: &[Arg], input: &str) -> String {
        parse_args(specs, input).unwrap_err().to_string()
    }

    #[test]
    fn passes_an_unparsable_optional_argument_on_to_the_next_one() {
        assert_eq!(
            parse_args(&timeout(), "spammer stop spamming").unwrap(),
            args(&[
                ("user", Value::User("spammer".into())),
                ("duration", Value::Duration(600)),
                ("reason", Value::Text("stop spamming".into())),
            ])
        );
    }

    #[test]
    fn reads_durations_with_units_in_the_arguments_unit() {
        let timeout = parse_args(&timeout(), "spammer 1h").unwrap();
        let follower_only = parse_args(&follower_only(), "1d").unwrap();

        assert_eq!(timeout.0["duration"], Value::Duration(3600));
        assert_eq!(
            follower_only,
            args(&[
                ("enabled", Value::Bool(true)),
                ("duration", Value::Duration(1440)),
            ])
        );
    }

    #[test]
    fn turns_off_settings_that_accept_off() {
        assert_eq!(
            parse_args(&slow(), "off").unwrap(),
            args(&[("duration", Value::Duration(0))])
        );
        assert_eq!(
            parse_args(&follower_only(), "off").unwrap(),
            args(&[
                ("enabled", Value::Bool(false)),
                ("duration", Value::Duration(0)),
            ])
        );
    }

    #[test]
    fn rejects_durations_out_of_range() {
        assert_eq!(
            error(&timeout(), "spammer 3w"),
            "Duration must be between 1 and 1,209,600 seconds (14 days)."
        );
        assert_eq!(
            error(&slow(), "5m"),
            "Duration must be between 3 and 120 seconds (2 minutes)."
        );
    }

    #[test]
    fn blames_the_skipped_argument_for_a_token_nothing_takes() {
        assert_eq!(
            error(&follower_only(), "soon"),
            "Invalid boolean value. Use 'on/off' or 'true/false'."
        );
        assert_eq!(
            error(&slow(), "fast"),
            "Invalid duration \"fast\". Use a number with an optional unit, such as 30s, 10m, or 1h."
        );
    }

    #[test]
    fn requires_arguments_that_arent_optional() {
        let warn = [
            Arg::new("user", ArgKind::User),
            Arg::new("reason", ArgKind::Text),
        ];

        assert_eq!(error(&warn, "spammer"), "Missing reason argument.");
        assert_eq!(error(&warn, ""), "Missing user argument.");
    }

    #[test]
    fn reads_users_by_their_lowercased_login() {
        let args = parse_args(&timeout(), "@Spammer").unwrap();
        assert_eq!(args.text("user"), Some("spammer"));
    }

    #[test]
    fn keeps_the_spacing_inside_text_arguments() {
        let announce = [Arg::new("message", ArgKind::Text)];
        let args = parse_args(&announce, " hello   world ").unwrap();

        assert_eq!(args.text("message"), Some("hello   world"));
    }

    #[test]
    fn rejects_malformed_durations() {
        for token in ["", "h", "1.", ".5", "1.2.3", "1x", "-1", "1hh"] {
            assert_eq!(parse_duration(token, Unit::Seconds), None, "{token:?}");
        }

        assert_eq!(parse_duration("1.5H", Unit::Minutes), Some(90.0));
        assert_eq!(parse_duration("2mo", Unit::Days), Some(60.0));
    }
}
