//! What the game is running: the executable's version and the store it came
//! from, and a way to ask "does this text fit that runtime?".
//!
//! Script-extender mods ship one build per game version (`1.5.97`, `1.6.1170`,
//! `1.7.x`, GOG vs Steam). Picking the wrong one is the most common reason a
//! modded game fails to start, so file listings, FOMOD options and the
//! doctor all use [`fit`] to prefer the build that matches [`RuntimeInfo`].

use std::fmt;
use std::path::Path;

use serde::{Serialize, Serializer};

use crate::library::Game;
use crate::paths::join_rel;

/// A four-part file version (`1.6.1179.0`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub revision: u32,
}

impl Version {
    pub fn new(major: u32, minor: u32, build: u32) -> Self {
        Self { major, minor, build, revision: 0 }
    }

    /// Parses `1.6.1179` or `1.6.1179.0`.
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.trim().split('.');
        let mut next = || it.next()?.parse::<u32>().ok();
        let (major, minor, build) = (next()?, next()?, next()?);
        let revision = match it.next() {
            Some(r) => r.parse().ok()?,
            None => 0,
        };
        it.next().is_none().then_some(Self { major, minor, build, revision })
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.build)?;
        if self.revision != 0 {
            write!(f, ".{}", self.revision)?;
        }
        Ok(())
    }
}

impl Serialize for Version {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// Where the installed game came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Store {
    Steam,
    Gog,
    Epic,
}

/// The game's version and store, as far as they can be read from its folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RuntimeInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Version>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub store: Option<Store>,
}

impl RuntimeInfo {
    pub fn describe(&self) -> String {
        match (self.version, self.store) {
            (Some(v), Some(s)) => format!("{v}, {s:?}"),
            (Some(v), None) => v.to_string(),
            (None, Some(s)) => format!("{s:?}"),
            (None, None) => "unknown".into(),
        }
    }
}

/// Guesses the store from files the stores leave in the game folder.
pub fn detect_store(root: &Path) -> Option<Store> {
    let names: Vec<String> =
        std::fs::read_dir(root).ok()?.flatten().map(|e| e.file_name().to_string_lossy().to_ascii_lowercase()).collect();
    let has = |f: &dyn Fn(&str) -> bool| names.iter().any(|n| f(n));
    if has(&|n| n.starts_with("goggame-") || n == "galaxy64.dll") {
        Some(Store::Gog)
    } else if has(&|n| n == ".egstore") {
        Some(Store::Epic)
    } else if has(&|n| n == "steam_api64.dll" || n == "steam_api.dll" || n == "steam_appid.txt") {
        Some(Store::Steam)
    } else {
        None
    }
}

impl Game {
    /// The version of the game's default executable and its store. The
    /// executable is the one the game runs in the view: an enabled mod can
    /// provide another build of it (a downgrade kept out of the game folder).
    pub fn runtime(&self) -> RuntimeInfo {
        let exe = self
            .spec()
            .executables
            .iter()
            .find(|e| e.default)
            .map(|e| self.provider_of(&e.path).unwrap_or_else(|| join_rel(self.root(), &e.path)));
        RuntimeInfo { version: exe.and_then(|p| crate::pe::file_version(&p)), store: detect_store(self.root()) }
    }
}

// ------------------------------------------------------------------ fit

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    /// The text names a build the runtime can use.
    Match,
    /// The text names only builds for other versions or another store.
    Mismatch,
    /// Nothing in the text says.
    Unknown,
}

/// How well a piece of text (a file name, a description, a FOMOD option)
/// fits a runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fit {
    /// Higher is better; negative is a mismatch.
    pub score: i32,
    pub verdict: Verdict,
    /// Why, in a few words (empty when unknown).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

impl Fit {
    pub fn unknown() -> Self {
        Self { score: 0, verdict: Verdict::Unknown, reason: String::new() }
    }
}

/// One game version (or range) the text talks about.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mention {
    from: Version,
    to: Option<Version>,
    /// `1.6.1130+`, "1.6.629 and later".
    open_ended: bool,
    /// The text caps the game version instead: "prior to 1.6.629" (`Some(false)`,
    /// that build excluded) or "1.5.97 and earlier" (`Some(true)`, included).
    upto: Option<bool>,
    /// `1.6.x`: every build of that series, not one build.
    series: bool,
}

/// Reads a `\d+.\d+.\d+(.\d+)?` token starting at char index `i`, or a
/// wildcard series (`1.6.x`). It may be glued to letters (`v1.6.1170`) but not
/// to more digits.
fn version_at(chars: &[char], i: usize) -> Option<(Version, usize, bool)> {
    if !chars.get(i)?.is_ascii_digit() || (i > 0 && (chars[i - 1].is_ascii_digit() || chars[i - 1] == '.')) {
        return None;
    }
    if let Some((v, end)) = series_at(chars, i) {
        return Some((v, end, true));
    }
    let mut end = i;
    let mut dots = 0;
    while end < chars.len() {
        let c = chars[end];
        if c.is_ascii_digit() {
            end += 1;
        } else if c == '.' && dots < 3 && chars.get(end + 1).is_some_and(char::is_ascii_digit) {
            dots += 1;
            end += 1;
        } else {
            break;
        }
    }
    if dots < 2 || chars.get(end).is_some_and(|c| c.is_alphabetic()) {
        return None;
    }
    let text: String = chars[i..end].iter().collect();
    Version::parse(&text).map(|v| (v, end, false))
}

/// `1.6.x`, `1.6.X`, `1.6.*`: any build of that series. Authors write this on
/// files that work with every build of a branch (`v1.5.x / v1.6.x`).
fn series_at(chars: &[char], i: usize) -> Option<(Version, usize)> {
    let number = |at: &mut usize| {
        let start = *at;
        while chars.get(*at).is_some_and(char::is_ascii_digit) {
            *at += 1;
        }
        (*at > start).then(|| chars[start..*at].iter().collect::<String>().parse::<u32>().ok()).flatten()
    };
    let mut j = i;
    let major = number(&mut j)?;
    if chars.get(j) != Some(&'.') {
        return None;
    }
    j += 1;
    let minor = number(&mut j)?;
    if chars.get(j) != Some(&'.') {
        return None;
    }
    j += 1;
    let wildcard = *chars.get(j)?;
    if !matches!(wildcard, 'x' | 'X' | '*') || chars.get(j + 1).is_some_and(|c| c.is_alphanumeric()) {
        return None;
    }
    Some((Version::new(major, minor, 0), j + 1))
}

fn mentions(text: &str, rt: Version) -> Vec<Mention> {
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = text.to_lowercase().chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some((from, end, series)) = version_at(&chars, i) {
            let mut mention = Mention { from, to: None, open_ended: false, upto: None, series };
            let mut next = end;
            if !series {
                let tail: String = lower[end..(end + 14).min(lower.len())].iter().collect();
                let tail = tail.trim_start();
                let head: String = lower[i.saturating_sub(14)..i].iter().collect();
                let head = head.trim_end();
                if ["prior to", "before", "pre-", "pre", "older than", "earlier than", "lower than", "below", "<"]
                    .iter()
                    .any(|p| head.ends_with(p) && !head[..head.len() - p.len()].ends_with(char::is_alphanumeric))
                {
                    mention.upto = Some(false);
                } else if ["up to", "until", "through", "<="].iter().any(|p| head.ends_with(p))
                    || [
                        "and earlier",
                        "or earlier",
                        "and older",
                        "or older",
                        "and below",
                        "or below",
                        "and lower",
                        "or lower",
                    ]
                    .iter()
                    .any(|p| tail.starts_with(p))
                {
                    mention.upto = Some(true);
                } else if tail.starts_with('+')
                    || [
                        "and later",
                        "or later",
                        "and newer",
                        "or newer",
                        "and higher",
                        "or higher",
                        "and above",
                        "or above",
                        "and up",
                    ]
                    .iter()
                    .any(|p| tail.starts_with(p))
                {
                    mention.open_ended = true;
                } else {
                    // `1.6.629 - 1.6.640`, `1.6.629 to 1.6.640`.
                    let mut j = end;
                    while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                        j += 1;
                    }
                    if chars.get(j).is_some_and(|c| matches!(c, '-' | '–' | '—')) {
                        j += 1;
                    } else if lower[j.min(lower.len())..].starts_with(&['t', 'o', ' ']) {
                        j += 3;
                    } else {
                        j = usize::MAX;
                    }
                    if j != usize::MAX {
                        while chars.get(j).is_some_and(|c| c.is_whitespace()) {
                            j += 1;
                        }
                        if let Some((to, e2, false)) = version_at(&chars, j) {
                            mention.to = Some(to);
                            next = e2;
                        }
                    }
                }
            }
            out.push(mention);
            i = next.max(i + 1);
            continue;
        }
        // `AE1170`: a build number of the runtime's own series.
        if matches!(lower[i], 'a') && lower.get(i + 1) == Some(&'e') && (i == 0 || !chars[i - 1].is_alphanumeric()) {
            let digits: String = chars[i + 2..].iter().take_while(|c| c.is_ascii_digit()).collect();
            let after = chars.get(i + 2 + digits.len());
            if (3..=4).contains(&digits.len()) && !after.is_some_and(|c| c.is_alphanumeric()) {
                if let Ok(build) = digits.parse() {
                    out.push(Mention {
                        from: Version::new(rt.major, rt.minor, build),
                        to: None,
                        open_ended: false,
                        upto: None,
                        series: false,
                    });
                }
                i += 2 + digits.len();
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Whether a version in text can be a *game* version rather than a mod's own
/// (`MCM Helper 1.6.3`): same major, and a build number as large as game
/// builds are when the runtime's is. A wildcard series is always about the
/// game, so only the major has to match.
fn relevant(m: &Mention, rt: Version) -> bool {
    let v = m.from;
    if m.series {
        return v.major == rt.major;
    }
    v.major == rt.major && (same_series(v, rt) && rt.build < 50 || v.build >= 50 && rt.build >= 50)
}

fn same_series(a: Version, b: Version) -> bool {
    a.major == b.major && a.minor == b.minor
}

fn score_mention(m: &Mention, rt: Version) -> (i32, String) {
    let upto = |v: Version| (v.major, v.minor, v.build);
    if m.series {
        return if same_series(m.from, rt) {
            (75, format!("for {}.{}.x", m.from.major, m.from.minor))
        } else {
            (-100, format!("only for {}.{}.x", m.from.major, m.from.minor))
        };
    }
    if let Some(to) = m.to {
        return if upto(m.from) <= upto(rt) && upto(rt) <= upto(to) {
            (90, format!("covers {}-{to}", m.from))
        } else {
            (-100, format!("only for {}-{to}", m.from))
        };
    }
    if let Some(inclusive) = m.upto {
        let fits = if inclusive { upto(rt) <= upto(m.from) } else { upto(rt) < upto(m.from) };
        let bound = if inclusive { "up to" } else { "before" };
        return if fits {
            (50, format!("for versions {bound} {}", m.from))
        } else {
            (-90, format!("only for versions {bound} {}", m.from))
        };
    }
    if m.open_ended {
        return if upto(rt) >= upto(m.from) {
            (50, format!("for {}+", m.from))
        } else {
            (-90, format!("needs {}+", m.from))
        };
    }
    if !same_series(m.from, rt) {
        (-100, format!("built for {}", m.from))
    } else if m.from.build == rt.build {
        (100, format!("built for {}", m.from))
    } else if m.from.build < rt.build {
        // The closest older build of the same series is the best fit.
        (60 + (m.from.build * 30 / rt.build.max(1)) as i32, format!("built for {}", m.from))
    } else {
        (-80, format!("built for newer {}", m.from))
    }
}

fn has_word(lower: &str, word: &str) -> bool {
    lower.match_indices(word).any(|(i, _)| {
        let before = lower[..i].chars().next_back();
        let after = lower[i + word.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// "All versions including 1.7.99+": the versions it names are examples,
/// not limits.
const EVERY_VERSION: [&str; 6] =
    ["all versions", "all game versions", "any version", "every version", "version independent", "version-independent"];

/// How well `text` fits `rt`: versions it names, and GOG/Steam mentions.
pub fn fit(text: &str, rt: &RuntimeInfo) -> Fit {
    let lower = text.to_lowercase();
    let mut score = 0;
    let mut notes = Vec::new();

    if let Some(v) = rt.version {
        let scored: Vec<(i32, String)> =
            mentions(text, v).iter().filter(|m| relevant(m, v)).map(|m| score_mention(m, v)).collect();
        let every = EVERY_VERSION.iter().any(|p| has_word(&lower, p));
        // "Works with A or B": any match is enough; otherwise the worst counts.
        if let Some(best) = scored.iter().filter(|(s, _)| *s > 0).max_by_key(|(s, _)| *s) {
            score += best.0;
            notes.push(format!("{} (game {v})", best.1));
        } else if every {
            score += 50;
            notes.push("for every game version".into());
        } else if let Some(worst) = scored.iter().min_by_key(|(s, _)| *s) {
            score += worst.0;
            notes.push(format!("{} (game {v})", worst.1));
        }
    }
    if let Some(store) = rt.store {
        let (gog, steam) = (has_word(&lower, "gog"), has_word(&lower, "steam"));
        match store {
            Store::Gog if gog => {
                score += 25;
                notes.push("GOG build".into());
            }
            Store::Gog if steam => {
                score -= 20;
                notes.push("Steam build, game is GOG".into());
            }
            Store::Steam if steam => {
                score += 25;
                notes.push("Steam build".into());
            }
            Store::Steam if gog => {
                score -= 40;
                notes.push("GOG build, game is Steam".into());
            }
            _ => {}
        }
    }
    let verdict = match score {
        s if s > 0 => Verdict::Match,
        s if s < 0 => Verdict::Mismatch,
        _ => Verdict::Unknown,
    };
    Fit { score, verdict, reason: notes.join("; ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOG: RuntimeInfo = RuntimeInfo {
        version: Some(Version { major: 1, minor: 6, build: 1179, revision: 0 }),
        store: Some(Store::Gog),
    };

    #[test]
    fn versions_parse_and_print() {
        assert_eq!(Version::parse("1.6.1179.0").unwrap().to_string(), "1.6.1179");
        assert_eq!(Version::parse("1.6.1179").unwrap(), Version::new(1, 6, 1179));
        assert!(Version::parse("1.6").is_none());
        assert!(Version::parse("1.6.x").is_none());
    }

    #[test]
    fn and_higher_is_open_ended() {
        // SPID: "Supports Skyrim SE 1.5.97 Supports Skyrim AE 1.6.640 and higher."
        let rt = RuntimeInfo { version: Some(Version::new(1, 7, 104)), store: Some(Store::Steam) };
        let f = fit("Supports Skyrim SE 1.5.97 Supports Skyrim AE 1.6.640 and higher.", &rt);
        assert_eq!(f.verdict, Verdict::Match, "{f:?}");
        assert_eq!(fit("For 1.6.1170 or higher", &rt).verdict, Verdict::Match);
    }

    #[test]
    fn exact_beats_older_beats_newer() {
        let exact = fit("For Skyrim 1.6.1179", &GOG);
        let older = fit("For Skyrim 1.6.1170", &GOG);
        let oldest = fit("For Skyrim 1.6.640", &GOG);
        let newer = fit("For Skyrim 1.7.99", &GOG);
        assert!(
            exact.score > older.score && older.score > oldest.score && oldest.score > 0,
            "{exact:?} {older:?} {oldest:?}"
        );
        assert_eq!(newer.verdict, Verdict::Mismatch);
        assert_eq!(fit("SE 1.5.97", &GOG).verdict, Verdict::Mismatch);
    }

    #[test]
    fn ranges_and_open_ended() {
        assert_eq!(fit("Skyrim Special Edition 1.6.629 - 1.6.640", &GOG).verdict, Verdict::Mismatch);
        assert_eq!(fit("Skyrim 1.6.318–1.6.1200", &GOG).verdict, Verdict::Match);
        assert_eq!(fit("MCM Helper (1.6.1130+)", &GOG).verdict, Verdict::Match);
        assert_eq!(fit("Steam 1.7.99+ and VR", &GOG).verdict, Verdict::Mismatch);
        assert_eq!(fit("needs 1.6.1170 and later", &GOG).verdict, Verdict::Match);
    }

    #[test]
    fn prior_to_and_earlier_cap_the_version() {
        // SmoothCam's FOMOD: the pre-629 build must lose to the 629+ one on 1.6.1170.
        let rt = RuntimeInfo { version: Some(Version::new(1, 6, 1170)), store: Some(Store::Steam) };
        let pre = fit("For use with Skyrim Anniversary Edition, versions prior to 1.6.629", &rt);
        let post = fit("For use with Skyrim Anniversary Edition, 1.6.629+", &rt);
        assert_eq!(pre.verdict, Verdict::Mismatch, "{pre:?}");
        assert_eq!(post.verdict, Verdict::Match, "{post:?}");
        assert_eq!(fit("For use with Skyrim Special Edition, 1.5.97 and earlier", &rt).verdict, Verdict::Mismatch);
        let old = RuntimeInfo { version: Some(Version::new(1, 6, 353)), store: Some(Store::Steam) };
        assert_eq!(fit("versions prior to 1.6.629", &old).verdict, Verdict::Match);
        assert_eq!(fit("Works up to 1.6.1170", &rt).verdict, Verdict::Match);
    }

    #[test]
    fn every_version_overrides_the_examples_it_names() {
        // Grass Cache Helper NG's file description.
        let f = fit("Compatible with SE/AE/VR/GOG all versions including 1.7.99+.", &GOG);
        assert_eq!(f.verdict, Verdict::Match, "{f:?}");
        assert_eq!(fit("Version independent, tested on 1.7.99", &GOG).verdict, Verdict::Match);
        // A build named next to it that fits still counts as that build.
        assert!(fit("all versions, built for 1.6.1179", &GOG).score > 50);
    }

    #[test]
    fn wildcard_series_cover_every_build_of_it() {
        let f = fit("For game versions v1.5.x / v1.6.x", &GOG);
        assert_eq!(f.verdict, Verdict::Match, "{f:?}");
        assert_eq!(fit("Skyrim 1.6.x only", &GOG).verdict, Verdict::Match);
        assert_eq!(fit("Skyrim 1.5.x only", &GOG).verdict, Verdict::Mismatch);
        assert_eq!(fit("Skyrim 1.7.x", &GOG).verdict, Verdict::Mismatch);
        assert_eq!(fit("Skyrim 1.6.*", &GOG).verdict, Verdict::Match);
        // Glued to letters it is not a version.
        assert_eq!(fit("Skyrim 1.6.xbox", &GOG).verdict, Verdict::Unknown);
    }

    #[test]
    fn any_listed_build_that_fits_is_enough() {
        let f = fit("works with 1.5.97, 1.6.1170 and 1.7.99", &GOG);
        assert_eq!(f.verdict, Verdict::Match, "{f:?}");
    }

    #[test]
    fn ae_numbers_mean_the_runtime_series() {
        assert!(fit("AE1170", &GOG).score > 0);
        assert_eq!(fit("AE", &GOG).verdict, Verdict::Unknown);
        assert_eq!(fit("AE1.7.99", &GOG).verdict, Verdict::Mismatch);
        // Not a build: a resolution.
        assert_eq!(fit("AE2K textures", &GOG).verdict, Verdict::Unknown);
    }

    #[test]
    fn a_mods_own_version_is_not_a_game_version() {
        assert_eq!(fit("MCM Helper 1.6.3 by Exit-9B", &GOG), Fit::unknown());
        assert_eq!(fit("Papyrus Extender 6.5.2", &GOG), Fit::unknown());
        assert_eq!(fit("v4.3.9c", &GOG), Fit::unknown());
        // Small-build games: only the runtime's own series counts.
        let stardew = RuntimeInfo { version: Some(Version::new(1, 6, 8)), store: None };
        assert_eq!(fit("SMAPI 4.1.0", &stardew), Fit::unknown());
        assert_eq!(fit("Stardew 1.6.8", &stardew).verdict, Verdict::Match);
        // A leading "v" is fine for a real build.
        assert_eq!(fit("v1.6.1170", &GOG).verdict, Verdict::Match);
    }

    #[test]
    fn stores() {
        let gog = fit("GOG", &GOG);
        assert_eq!(gog.verdict, Verdict::Match);
        assert_eq!(fit("Steam", &GOG).verdict, Verdict::Mismatch);
        let steam = RuntimeInfo { store: Some(Store::Steam), ..GOG };
        assert_eq!(fit("GOG only", &steam).verdict, Verdict::Mismatch);
        assert_eq!(fit("Steam", &steam).verdict, Verdict::Match);
        // "gogo" is not "gog".
        assert_eq!(fit("Gogo textures", &GOG).verdict, Verdict::Unknown);
        assert_eq!(fit("nothing relevant", &GOG), Fit::unknown());
    }

    #[test]
    fn unknown_runtime_never_penalizes() {
        assert_eq!(fit("1.7.99 GOG", &RuntimeInfo::default()).verdict, Verdict::Unknown);
    }

    #[test]
    fn stores_from_files() {
        let t = tempfile::tempdir().unwrap();
        assert_eq!(detect_store(t.path()), None);
        std::fs::write(t.path().join("steam_api64.dll"), b"").unwrap();
        assert_eq!(detect_store(t.path()), Some(Store::Steam));
        std::fs::write(t.path().join("goggame-1711230643.info"), b"").unwrap();
        assert_eq!(detect_store(t.path()), Some(Store::Gog));
    }
}
