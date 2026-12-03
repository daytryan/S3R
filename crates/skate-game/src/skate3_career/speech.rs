//! In-challenge speech (spec 15.3, stage1_traces 1): which voice file retail plays for a presentation's
//! `Speech` / `SpeechNoWait` (character, line id). The id tables are the exe constants in `speech_tables.json`; the
//! files are the export's `speech/` folder and its `speech.json` (Task 7). [`Voice`] plays them for the lessons and
//! Follow the Leader. Not tested in play.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use bevy::prelude::*;
use serde::Deserialize;

use crate::skate_audio::StreamPcm;

/// eSk8Characters values the play function 0x824a4ee8 tests.
pub const REDA: u32 = 0x1E;
pub const SKATE_COACH: u32 = 0x1F;
pub const UNKNOWN: u32 = 0x27;
pub const CAMERA_MAN: u32 = 0x28;
/// No character (AudioCharacterOverride / HostCharacter unset).
pub const NONE: u32 = 0x68;

/// Ids from here up are scripted `nis.big` lines (0x824a4f30).
const SCRIPTED: u32 = 5000;
/// The coach's quit line, the one scripted line that stops the current one (0x824a5224-0x824a5284).
const QUIT: (u32, u32) = (SKATE_COACH, 5706);
/// Cameraman event 702 retry, which sets its second condition to 4 (0x824accb0).
const RETRY_EVENT: u32 = 0x8003;
/// Cameraman event 705 win (0x824acca8).
const WIN_EVENT: u32 = 0x8007;

/// The exe's tables: the 104 names sorted by hash (0x8257b43c..), main cast 0x8224f1b8, cameraman 0x8224f400.
struct Tables {
    names: Vec<(u32, u32)>,
    maincast: Vec<(u32, u32)>,
    cameraman: Vec<(u32, u32)>,
}

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Pairs {
        pairs: Vec<(u32, u32)>,
    }
    #[derive(Deserialize)]
    struct Json {
        maincast: Pairs,
        cameraman: Pairs,
        characters: Vec<(String, u32)>,
    }
    let json: Json = serde_json::from_str(include_str!("speech_tables.json")).expect("speech_tables.json parses");
    let mut names: Vec<_> = json.characters.iter().map(|(name, character)| (elf_hash(name), *character)).collect();
    names.sort_unstable();
    Tables { names, maincast: json.maincast.pairs, cameraman: json.cameraman.pairs }
});

/// The name hash 0x8296ea10 (ELF-style, but the high nibble folds in at bit 23, not 24).
#[must_use]
pub fn elf_hash(s: &str) -> u32 {
    s.bytes().fold(0, |h: u32, c| {
        let h = (h << 4).wrapping_add(u32::from(c));
        let g = h & 0xF000_0000;
        h ^ g ^ (g >> 23)
    })
}

/// A presentation's character name as the speech handler resolves it: a lower bound with no equality test over the
/// 104 names (0x8257c418-0x8257c44c), so an unknown name takes the next larger hash's character (`Slappy` is
/// Vacant10, 62). `Unknown` becomes `override_` unless that is [`NONE`] (0x8257c458-0x8257c4b8).
#[must_use]
pub fn speaker(name: &str, override_: u32) -> u32 {
    let names = &TABLES.names;
    let hash = elf_hash(name);
    // INFERRED (retail reads the map's end node past the largest hash; no name lands there in stage 1).
    let found = names.get(names.partition_point(|&(h, _)| h < hash)).map_or(NONE, |&(_, character)| character);
    if found == UNKNOWN && override_ != NONE { override_ } else { found }
}

/// A line's takes in play order (0x82482130): more than two are a deck shuffled by `count / 2` random swaps at the
/// start of each cycle (0x824821c0), so each take plays once per cycle; two alternate in directory order, first take
/// first; one always plays. Nothing resets it, so a Retry keeps the deck (stage1_traces 1.3).
#[derive(Clone, Debug)]
pub struct Deck {
    order: Vec<usize>,
    cursor: usize,
}

impl Deck {
    /// `count` takes in directory order.
    #[must_use]
    pub fn new(count: usize) -> Self {
        Self { order: (0..count).collect(), cursor: 0 }
    }

    /// The next take's index. `rng(n)` is retail's `rand() % n` (0x82a8af10).
    ///
    /// # Panics
    ///
    /// On a deck of no takes.
    pub fn next(&mut self, rng: &mut impl FnMut(usize) -> usize) -> usize {
        let n = self.order.len();
        if self.cursor == 0 && n > 2 {
            for _ in 0..n / 2 {
                // INFERRED (a swap of two random indexes; 0x824821c0's body is summarized, not dumped).
                let (a, b) = (rng(n) % n, rng(n) % n);
                self.order.swap(a, b);
            }
        }
        let take = self.order[self.cursor];
        self.cursor = (self.cursor + 1) % n;
        take
    }
}

/// One line's files and their deck.
struct Line {
    files: Vec<String>,
    deck: Deck,
}

impl Line {
    fn new(files: Vec<String>) -> Self {
        Self { deck: Deck::new(files.len()), files }
    }

    /// A line with no file plays nothing (`62_5033`, stage1_traces 1.4).
    fn play(&mut self, dir: &Path, rng: &mut impl FnMut(usize) -> usize) -> Option<PathBuf> {
        if self.files.is_empty() {
            return None;
        }
        Some(dir.join(&self.files[self.deck.next(rng)]))
    }
}

/// A bank event: its condition kinds (the `.evt` record's condition list) and its entries' masks per condition.
struct Event {
    conditions: Vec<u32>,
    entries: Vec<(Vec<u32>, Line)>,
    tuning: Tuning,
}

/// An event's aud_speecheventtuning (tSpeechTuning; tools/skate3_career.py speech_tuning): the gaps 0x824a8c78 holds a
/// bank line to and the chance 0x824a75f0 plays it on. An event no record names plays under `default`: no gap, always.
#[derive(Clone, Copy, Debug, Deserialize)]
struct Tuning {
    /// +0x08: seconds since the speaker's last line of the bank, when above 0.
    speaker_gap: f64,
    /// +0x18 / +0x34 (the coach) / +0x38 (Reda): seconds since the speaker's last line of this event (0x824ac7a8).
    repeat: f64,
    repeat_coach: f64,
    repeat_reda: f64,
    /// +0x14: percent; plays when (rand() % 1000) x 0.1 is below it, or always from 99.9.
    chance: f64,
}

impl Default for Tuning {
    fn default() -> Self {
        Self { speaker_gap: 0., repeat: 0., repeat_coach: 0., repeat_reda: 0., chance: 100. }
    }
}

/// INFERRED (stage1_traces 1.5: the matcher 0x824f2df0 was not traced): an entry plays when each nonzero mask
/// shares a bit with its condition's value; a 0 mask is any. Kinds count from 1 (`query[0]` is kind 1).
fn matches(masks: &[u32], conditions: &[u32], query: [u32; 2]) -> bool {
    masks.iter().enumerate().all(|(i, &mask)| {
        let kind = conditions.get(i).map_or(i + 1, |&kind| kind as usize);
        mask == 0 || mask & kind.checked_sub(1).and_then(|k| query.get(k)).copied().unwrap_or(0) != 0
    })
}

/// A main-cast speaker's two mask words. INFERRED (from the bank's file names, stage1_traces 1.5): word 1 is bit
/// `character - 1` for 1..=29 (Fairfax 1, Haslam 4, MApple 0x200, LizKing 0x1000000); word 2 is Abita 2, Burnette
/// 4, Reda 8, SkateCoach 0x10, 77 0x80.
fn cast_masks(character: u32) -> [u32; 2] {
    let word1 = if (1..=29).contains(&character) { 1 << (character - 1) } else { 0 };
    let word2 = match character {
        38 => 2,
        37 => 4,
        REDA => 8,
        SKATE_COACH => 0x10,
        77 => 0x80,
        _ => 0,
    };
    [word1, word2]
}

/// `speech/speech.json` (Task 7).
#[derive(Deserialize)]
struct Index {
    scripted: HashMap<String, Vec<String>>,
    banks: HashMap<String, HashMap<u32, Vec<Entry>>>,
    /// Each event's condition kinds, in its entries' mask order; absent, the masks are kinds 1, 2, ...
    #[serde(default)]
    conditions: HashMap<String, HashMap<u32, Vec<u32>>>,
    /// Each bank event's tuning (User preview 11-08 P1); absent, every event plays under `default`.
    #[serde(default)]
    tuning: HashMap<String, HashMap<u32, Tuning>>,
}

#[derive(Deserialize)]
struct Entry {
    masks: Vec<u32>,
    files: Vec<String>,
}

/// The speech object: scripted lines by (character, id) (the `nisresident.big` table 0x824a5a08), the main-cast and
/// cameraman bank events, and the scripted line playing (state 2 at +0x1bd28).
pub struct Speech {
    dir: PathBuf,
    scripted: HashMap<(u32, u32), Line>,
    maincast: HashMap<u32, Event>,
    cameraman: HashMap<u32, Event>,
    playing: Option<(u32, u32)>,
    rng: Box<dyn FnMut(usize) -> usize + Send + Sync>,
    /// When a bank line last played (0x824a90b8): by (cameraman bank, speaker, event), and by (cameraman bank, speaker).
    said: HashMap<(bool, u32, u32), f64>,
    spoke: HashMap<(bool, u32), f64>,
    /// The game clock (seconds) a request is asked at; [`Voice::say`] sets it.
    pub now: f64,
}

impl Speech {
    /// Reads `speech.json` (`index`); the files are under `dir`. `rng(n)` is the game's random source, an index below
    /// `n`.
    ///
    /// # Errors
    ///
    /// The index does not parse, or a scripted key is not `<character>_<id>`.
    pub fn new(index: &str, dir: &Path, rng: impl FnMut(usize) -> usize + Send + Sync + 'static) -> Result<Self, serde_json::Error> {
        let Index { scripted, mut banks, mut conditions, mut tuning } = serde_json::from_str(index)?;
        let mut lines = HashMap::new();
        for (key, files) in scripted {
            // atoi of both halves, as 0x824a5c58-0x824a5c70 reads the `.snr` names.
            let parsed = key.split_once('_').and_then(|(c, id)| Some((c.parse::<u32>().ok()?, id.parse::<u32>().ok()?)));
            let Some(line) = parsed else {
                return Err(serde::de::Error::custom(format!("speech.json: scripted key {key:?} is not <character>_<id>")));
            };
            lines.insert(line, Line::new(files));
        }
        let mut bank = |name: &str| -> HashMap<u32, Event> {
            let kinds = conditions.remove(name).unwrap_or_default();
            let tunings = tuning.remove(name).unwrap_or_default();
            let events = banks.remove(name).unwrap_or_default();
            events
                .into_iter()
                .map(|(event, entries)| {
                    let conditions = kinds.get(&event).cloned().unwrap_or_default();
                    let entries = entries.into_iter().map(|e| (e.masks, Line::new(e.files))).collect();
                    let tuning = tunings.get(&event).copied().unwrap_or_default();
                    (event, Event { conditions, entries, tuning })
                })
                .collect()
        };
        let (maincast, cameraman) = (bank("maincast"), bank("cameraman"));
        Ok(Self { dir: dir.to_owned(), scripted: lines, maincast, cameraman, playing: None, rng: Box::new(rng), said: HashMap::new(), spoke: HashMap::new(), now: 0.0 })
    }

    /// The file to play for `character`'s line `id` (the override already applied, as [`speaker`] does) under a row
    /// whose HostCharacter is `host`, or `None` for nothing.
    ///
    /// Scripted (`id >= 5000`): dropped while a scripted line plays, except the coach's 5706, whose file comes back
    /// for the caller to play in place of the current scripted line. Bank lines play beside it (0x824a4ee8 tests the
    /// state on the scripted path only). Not retail (user 10-20): retail's "starting" state, in which a request fails,
    /// is the frame the stream opens; here a line plays the frame it is asked for, so 5706 always stops the current
    /// line.
    #[cfg(test)]
    #[must_use]
    pub fn request(&mut self, character: u32, id: u32, host: u32) -> Option<PathBuf> {
        self.request_arg(character, id, host, None)
    }

    /// [`Speech::request`] for a ChallengeSpeech call with its third argument (`arg`, 0x82843748: the request's last word,
    /// -1 when the Lua gives none); None is a presentation's request, as before.
    #[must_use]
    pub fn request_arg(&mut self, character: u32, id: u32, host: u32, arg: Option<i32>) -> Option<PathBuf> {
        if id >= SCRIPTED {
            if self.playing.is_some() && (character, id) != QUIT {
                return None;
            }
            let path = self.scripted.get_mut(&(character, id))?.play(&self.dir, &mut self.rng)?;
            self.playing = Some((character, id));
            return Some(path);
        }
        let (table, events, mut query) = match character {
            CAMERA_MAN => {
                // The speaker mask by host (0x824acc5c-0x824acc94): 2 the `_30_` files, 4 `_31_`, 1 `_40_`.
                let speaker = match host {
                    REDA => 2,
                    SKATE_COACH => 4,
                    _ => 1,
                };
                // INFERRED (the second condition is 705's caller argument, not passed here; 1 picks win_sc1).
                (&TABLES.cameraman, &mut self.cameraman, [speaker, 1])
            }
            // INFERRED (retail asks 0x824f8248 / 0x824f7708 for a nearby world speaker; no stage-1 line reaches one:
            // every Unknown request that is not overridden is id 0 or 801, in no table).
            UNKNOWN => return None,
            // INFERRED (Cuz / Cyrus go to 0x824aa148, not traced, and the living-world records to 0x824ab590; neither
            // speaks in stage 1): every other character uses the main-cast bank (0x824ac050).
            _ => (&TABLES.maincast, &mut self.maincast, cast_masks(character)),
        };
        // An id in no table plays nothing (0x824ac09c, 0x824acc30).
        let event = table.iter().find(|&&(line, _)| line == id).map(|&(_, event)| event)?;
        if character == CAMERA_MAN && event == RETRY_EVENT {
            query[1] = 4;
        }
        // 0x8007 (705 win) takes the call's argument as its second condition (0x824acca8); -1 sets every bit.
        if let (CAMERA_MAN, WIN_EVENT, Some(arg)) = (character, event, arg) {
            query[1] = arg as u32;
        }
        let Event { conditions, entries, tuning } = events.get_mut(&event)?;
        // User preview 11-08 P1: the gate 0x824a8c78 and the chance 0x824a75f0, the main cast's at 0x824ac830-0x824ac850
        // (the repeat by speaker, 0x824ac7a8-0x824ac7d4), the cameraman's at 0x824ad054 (Reda's repeat when its speaker
        // mask is 2, the `_30_` files, 0x824acfe0-0x824acff8; INFERRED: +0xC there is that mask).
        let bank = character == CAMERA_MAN;
        let repeat = match (bank, character) {
            (true, _) if query[0] == 2 => tuning.repeat_reda,
            (true, _) => tuning.repeat,
            (false, SKATE_COACH) => tuning.repeat_coach,
            (false, REDA) => tuning.repeat_reda,
            (false, _) => tuning.repeat,
        };
        let since = |at: Option<&f64>| at.map_or(f64::INFINITY, |at| self.now - at);
        if since(self.said.get(&(bank, character, event))) < repeat
            || (tuning.speaker_gap > 0. && since(self.spoke.get(&(bank, character))) < tuning.speaker_gap)
        {
            return None;
        }
        if tuning.chance < 99.9 && (self.rng)(1000) as f64 * 0.1 >= tuning.chance {
            return None;
        }
        // INFERRED (the entries' weights 0x39 / 0x2D are not applied; the first match plays).
        let (_, line) = entries.iter_mut().find(|(masks, _)| matches(masks, conditions, query))?;
        // INFERRED (which take of a `.dat` plays was not traced; the scripted deck stands in).
        let path = line.play(&self.dir, &mut self.rng)?;
        self.said.insert((bank, character, event), self.now);
        self.spoke.insert((bank, character), self.now);
        Some(path)
    }

    /// `character`'s line `id` ended (its speech-done message): a scripted line no longer blocks others. A stopped
    /// line's late end does not unblock the 5706 that replaced it.
    pub fn finished(&mut self, character: u32, id: u32) {
        if self.playing == Some((character, id)) {
            self.playing = None;
        }
    }
}

/// A row's speakers (rows/<row>.json `speech`, Task 6): HostCharacter and AudioCharacterOverride, [`NONE`] when unset.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
pub struct Speakers {
    #[serde(rename = "HostCharacter")]
    host: Option<u32>,
    #[serde(rename = "AudioCharacterOverride")]
    over: Option<u32>,
}

impl Speakers {
    #[must_use]
    pub fn host(self) -> u32 {
        self.host.unwrap_or(NONE)
    }
    #[must_use]
    pub fn over(self) -> u32 {
        self.over.unwrap_or(NONE)
    }
}

/// The lines [`Voice::asked`] keeps.
const ASKED: usize = 16;

/// The career's in-challenge voice (spec 15.3): the lessons' and Follow the Leader's lines through [`Speech`] over the
/// export's `speech/`, each file played once on the Dialog volume. INFERRED (stage1_traces 1.1, spec 18 item 15): a
/// line's speech-done (what a waiting `Speech` ends on, 0x8257c588) comes when its file ends; a request that plays
/// nothing posts none, so a `Speech` waiting on it ends on its 10 s timer.
#[derive(Resource, Default)]
pub struct Voice {
    speech: Option<Speech>,
    /// speech.json was read (or could not be).
    read: bool,
    /// The lines playing: (character, id), their player, and when their file ends (seconds).
    playing: Vec<((u32, u32), Entity, f64)>,
    /// The last lines asked, oldest first (the log).
    pub asked: Vec<(u32, u32)>,
}

impl Voice {
    /// Plays `line` (character, id) of a row hosted by `host`, asked at `now` (seconds), from the export at `root`;
    /// whether a file plays. Take [`Voice::ended`] first each frame, so a line that has ended no longer holds the
    /// scripted path.
    #[allow(clippy::too_many_arguments)]
    pub fn say(
        &mut self,
        root: &Path,
        line: (u32, u32),
        host: u32,
        now: f64,
        commands: &mut Commands,
        pcm: &mut Assets<StreamPcm>,
        settings: PlaybackSettings,
    ) -> bool {
        self.say_arg(root, line, host, None, now, commands, pcm, settings)
    }

    /// [`Voice::say`] for a ChallengeSpeech call with its third argument ([`Speech::request_arg`]; SI5, the film and
    /// photo rows).
    #[allow(clippy::too_many_arguments)]
    pub fn say_arg(
        &mut self,
        root: &Path,
        line: (u32, u32),
        host: u32,
        arg: Option<i32>,
        now: f64,
        commands: &mut Commands,
        pcm: &mut Assets<StreamPcm>,
        settings: PlaybackSettings,
    ) -> bool {
        self.asked.push(line);
        if self.asked.len() > ASKED {
            self.asked.remove(0);
        }
        if !std::mem::replace(&mut self.read, true) {
            let dir = root.join("speech");
            let speech = std::fs::read_to_string(dir.join("speech.json"))
                .map_err(|e| e.to_string())
                .and_then(|index| Speech::new(&index, &dir, xorshift()).map_err(|e| e.to_string()));
            match speech {
                Ok(s) => self.speech = Some(s),
                Err(e) => warn!("Skate 3 career: no in-challenge speech ({}: {e})", dir.display()),
            }
        }
        let (character, id) = line;
        let Some(path) = self.speech.as_mut().and_then(|s| {
            s.now = now;
            s.request_arg(character, id, host, arg)
        }) else {
            return false;
        };
        // A scripted line here is the coach's 5706 replacing the one playing (0x824a5224-0x824a5284; request drops any
        // other). INFERRED: the line it stops posts no speech-done.
        if id >= SCRIPTED {
            self.playing.retain(|&((_, playing), player, _)| {
                if playing >= SCRIPTED {
                    commands.entity(player).try_despawn();
                }
                playing < SCRIPTED
            });
        }
        match crate::challenge::movie::read_wav(&path) {
            Ok(wav) => {
                let ends = now + wav.duration().as_secs_f64();
                self.playing.push((line, commands.spawn((AudioPlayer(pcm.add(wav)), settings)).id(), ends));
                true
            }
            Err(e) => {
                warn!("Skate 3 career: speech {}: {e}", path.display());
                // Nothing plays: the scripted path is free again.
                if let Some(s) = self.speech.as_mut() {
                    s.finished(character, id);
                }
                false
            }
        }
    }

    /// The lines whose file ended by `now`, in the order asked: each one's speech-done (character, id).
    pub fn ended(&mut self, now: f64) -> Vec<(u32, u32)> {
        let (done, playing): (Vec<_>, Vec<_>) = std::mem::take(&mut self.playing).into_iter().partition(|p| p.2 <= now);
        self.playing = playing;
        done.into_iter()
            .map(|(line, _, _)| {
                if let Some(s) = self.speech.as_mut() {
                    s.finished(line.0, line.1);
                }
                line
            })
            .collect()
    }
}

/// retail's `rand() % n` (0x82a8af10) for the decks: a xorshift seeded from the clock.
pub(crate) fn xorshift() -> impl FnMut(usize) -> usize + Send + Sync + 'static {
    let mut s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1);
    move |n| {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        s as usize % n.max(1)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    fn seeded(mut s: u32) -> impl FnMut(usize) -> usize + Send + Sync + 'static {
        move |n| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as usize % n
        }
    }

    fn never(_: usize) -> usize {
        panic!("no shuffle for two takes or fewer")
    }

    const INDEX: &str = r#"{
        "scripted": {"30_8572": ["8572_1.wav", "8572_2.wav"], "31_5706": ["5706_1.wav"], "62_5033": []},
        "banks": {
            "cameraman": {"32783": [
                {"masks": [1], "files": ["709_40_oob_0.wav"]},
                {"masks": [2], "files": ["709_30_oob_0.wav"]},
                {"masks": [4], "files": ["709_31_oob_0.wav"]}
            ]},
            "maincast": {"195": [
                {"masks": [4, 0], "files": ["1010_37_burn_wrap_0.wav"]},
                {"masks": [8, 0], "files": ["1010_30_Reda_wrap_0.wav"]}
            ]}
        },
        "conditions": {"cameraman": {"32783": [1]}, "maincast": {"195": [2, 1]}}
    }"#;

    fn speech() -> Speech {
        Speech::new(INDEX, Path::new("speech"), seeded(7)).unwrap()
    }

    fn name(path: Option<PathBuf>) -> Option<String> {
        path.map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
    }

    /// A 16-bit mono WAV of `frames` frames at 1000 Hz.
    fn wav(path: &Path, frames: u32) {
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + frames * 2).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&[1, 0, 1, 0]);
        b.extend_from_slice(&1000u32.to_le_bytes());
        b.extend_from_slice(&2000u32.to_le_bytes());
        b.extend_from_slice(&[2, 0, 16, 0]);
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(frames * 2).to_le_bytes());
        b.extend(std::iter::repeat_n(0u8, frames as usize * 2));
        std::fs::write(path, b).unwrap();
    }

    /// SI5: a ChallengeSpeech call's third argument is the cameraman's 705 (win) second condition (0x824acca8): the Lua's
    /// 1 (Killed It, objectives_shared 646) picks win_sc1, its 2 (Owned, 476) win_sc2; none (-1, every bit) the first
    /// entry; a presentation's request keeps the condition it had. INFERRED: arg 1 / 2 select mask 1 / 2
    /// (stage1_traces open question 5).
    #[test]
    fn the_cameraman_win_line_takes_the_calls_argument() {
        const WIN: &str = r#"{"scripted": {}, "banks": {"cameraman": {"32775": [
            {"masks": [1, 1], "files": ["705_40_win_sc1_0.wav"]},
            {"masks": [6, 1], "files": ["705_40_win_sc2_0.wav"]}
        ]}}, "conditions": {"cameraman": {"32775": [2, 1]}}}"#;
        let mut s = Speech::new(WIN, Path::new("speech"), seeded(7)).unwrap();
        let mut at = |arg| name(s.request_arg(CAMERA_MAN, 705, NONE, arg));
        assert_eq!(at(Some(1)).as_deref(), Some("705_40_win_sc1_0.wav"));
        assert_eq!(at(Some(2)).as_deref(), Some("705_40_win_sc2_0.wav"));
        assert_eq!(at(Some(-1)).as_deref(), Some("705_40_win_sc1_0.wav"));
        assert_eq!(at(None).as_deref(), Some("705_40_win_sc1_0.wav"), "a presentation's request as before");
    }

    /// Review 11-07 C3 / spec 15.3 (the B2 ruling moved in-challenge speech here): the career's voice plays a line's
    /// file on the Dialog volume and reports its speech-done when the file ends; a scripted line asked while one plays
    /// is dropped, except the coach's 5706, which takes over; a line with no file (62_5033) plays nothing.
    #[test]
    fn the_voice_plays_a_line_until_its_end() {
        use bevy::ecs::world::CommandQueue;
        use bevy::prelude::*;
        let root = std::env::temp_dir().join(format!("s3career-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("speech")).unwrap();
        let index = r#"{"scripted": {"31_5050": ["5050_1.wav"], "31_5051": ["5051_1.wav"], "31_5706": ["5706_1.wav"], "62_5033": []}, "banks": {}}"#;
        std::fs::write(root.join("speech/speech.json"), index).unwrap();
        for (file, frames) in [("5050_1.wav", 100), ("5051_1.wav", 100), ("5706_1.wav", 300)] {
            wav(&root.join("speech").join(file), frames);
        }
        let mut world = World::new();
        let (mut voice, mut pcm) = (Voice::default(), Assets::<crate::skate_audio::StreamPcm>::default());
        let mut say = |voice: &mut Voice, world: &mut World, line, now| {
            let mut queue = CommandQueue::default();
            let played = voice.say(&root, line, SKATE_COACH, now, &mut Commands::new(&mut queue, world), &mut pcm, PlaybackSettings::DESPAWN);
            queue.apply(world);
            played
        };
        assert!(say(&mut voice, &mut world, (31, 5050), 0.0), "31_5050 plays");
        let players = |world: &mut World| world.query::<&AudioPlayer<crate::skate_audio::StreamPcm>>().iter(world).count();
        assert_eq!(players(&mut world), 1);
        assert!(!say(&mut voice, &mut world, (31, 5051), 0.05), "a scripted line while one plays is dropped");
        assert!(voice.ended(0.05).is_empty());
        assert_eq!(voice.ended(0.11), [(31, 5050)], "its speech-done when the file ends (0.1 s)");
        assert!(say(&mut voice, &mut world, (31, 5051), 0.2));
        let before = players(&mut world);
        assert!(say(&mut voice, &mut world, (31, 5706), 0.25), "the quit line takes over");
        assert_eq!(players(&mut world), before, "the line it stopped is gone");
        assert!(!say(&mut voice, &mut world, (62, 5033), 0.3), "a line with no file plays nothing");
        assert_eq!(voice.asked.last(), Some(&(62, 5033)));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_three_take_line_plays_each_take_once_per_cycle() {
        let (mut deck, mut rng) = (Deck::new(3), seeded(1));
        let cycles: Vec<Vec<usize>> = (0..12).map(|_| (0..3).map(|_| deck.next(&mut rng)).collect()).collect();
        for cycle in &cycles {
            assert_eq!(cycle.iter().copied().collect::<BTreeSet<_>>(), BTreeSet::from([0, 1, 2]), "{cycles:?}");
        }
        assert!(cycles.iter().any(|c| *c != cycles[0]), "the deck reshuffles each cycle: {cycles:?}");
    }

    #[test]
    fn two_takes_alternate() {
        let mut deck = Deck::new(2);
        assert_eq!((0..5).map(|_| deck.next(&mut never)).collect::<Vec<_>>(), [0, 1, 0, 1, 0]);
    }

    #[test]
    fn one_take_repeats() {
        let mut deck = Deck::new(1);
        assert_eq!((0..3).map(|_| deck.next(&mut never)).collect::<Vec<_>>(), [0, 0, 0]);
    }

    #[test]
    fn a_request_during_a_scripted_line_is_dropped_except_5706() {
        let mut s = speech();
        assert_eq!(name(s.request(REDA, 8572, NONE)).as_deref(), Some("8572_1.wav"));
        assert_eq!(s.request(REDA, 8572, NONE), None);
        assert_eq!(name(s.request(SKATE_COACH, 5706, NONE)).as_deref(), Some("5706_1.wav"));
        s.finished(REDA, 8572);
        assert_eq!(s.request(REDA, 8572, NONE), None, "the stopped line's end does not unblock 5706");
        s.finished(SKATE_COACH, 5706);
        assert_eq!(name(s.request(REDA, 8572, NONE)).as_deref(), Some("8572_2.wav"), "dropped requests keep the deck");
    }

    #[test]
    fn slappy_is_vacant10_and_5033_plays_nothing() {
        assert_eq!(elf_hash("Slappy"), 0x05A2_8779);
        assert_eq!(elf_hash("Vacant10"), 0x0798_5CC0);
        assert_eq!(speaker("Slappy", CAMERA_MAN), 62);
        assert_eq!(speaker("Reda", CAMERA_MAN), REDA);
        assert_eq!(speaker("Unknown", CAMERA_MAN), CAMERA_MAN);
        assert_eq!(speaker("Unknown", NONE), UNKNOWN);
        let mut s = speech();
        assert_eq!(s.request(62, 5033, NONE), None);
        assert!(s.request(REDA, 8572, NONE).is_some(), "a line with no file blocks nothing");
    }

    #[test]
    fn an_id_in_no_table_plays_nothing() {
        let mut s = speech();
        assert_eq!(s.request(CAMERA_MAN, 0, REDA), None);
        assert_eq!(s.request(REDA, 0, NONE), None);
        assert_eq!(s.request(UNKNOWN, 801, REDA), None);
        assert_eq!(name(s.request(REDA, 1010, NONE)).as_deref(), Some("1010_30_Reda_wrap_0.wav"));
    }

    #[test]
    fn the_cameraman_bank_follows_the_host() {
        let mut s = speech();
        for (host, file) in [
            (REDA, "709_30_oob_0.wav"),
            (SKATE_COACH, "709_31_oob_0.wav"),
            (CAMERA_MAN, "709_40_oob_0.wav"),
            (NONE, "709_40_oob_0.wav"),
        ] {
            assert_eq!(name(s.request(CAMERA_MAN, 709, host)).as_deref(), Some(file), "host {host:#x}");
        }
    }

    /// User preview 11-08 P1: a bank line waits out its aud_speecheventtuning gaps (0x824a8c78): `repeat` (Reda's +0x38)
    /// since the character's last line of the event, `speaker_gap` (when above 0) since their last line of the bank, then
    /// plays on `chance` (0x824a75f0); an event no record names always plays. Times stamp when a line plays (0x824a90b8).
    #[test]
    fn a_bank_line_waits_out_its_tuning() {
        let index = r#"{"scripted": {}, "banks": {"maincast": {
            "7": [{"masks": [0, 8], "files": ["308_30_a.wav"]}], "8": [{"masks": [0, 8], "files": ["309_30_a.wav"]}],
            "9": [{"masks": [0, 8], "files": ["310_30_a.wav"]}], "195": [{"masks": [0, 8], "files": ["1010_30_a.wav"]}]}},
            "tuning": {"maincast": {
            "7": {"speaker_gap": 0, "repeat": 2, "repeat_coach": 3, "repeat_reda": 13, "chance": 100},
            "8": {"speaker_gap": 4, "repeat": 0, "repeat_coach": 0, "repeat_reda": 0, "chance": 100},
            "9": {"speaker_gap": 0, "repeat": 0, "repeat_coach": 0, "repeat_reda": 0, "chance": 0}}}}"#;
        let mut s = Speech::new(index, Path::new("speech"), seeded(5)).unwrap();
        let at = |s: &mut Speech, now, id| {
            s.now = now;
            name(s.request(REDA, id, NONE))
        };
        assert_eq!(at(&mut s, 0.0, 308).as_deref(), Some("308_30_a.wav"));
        assert_eq!(at(&mut s, 1.0, 309), None, "309's speaker gap: Reda spoke 1 s ago");
        assert_eq!(at(&mut s, 4.5, 309).as_deref(), Some("309_30_a.wav"));
        assert_eq!(at(&mut s, 5.0, 308), None, "308 repeats after Reda's 13 s, not the default 2 s");
        assert_eq!(at(&mut s, 13.5, 308).as_deref(), Some("308_30_a.wav"), "308 has no speaker gap");
        assert!((0..20).all(|i| at(&mut s, 100.0 + f64::from(i), 310).is_none()), "chance 0 never plays");
        assert!((0..3).all(|i| at(&mut s, 200.0 + f64::from(i) * 0.01, 1010).is_some()), "no tuning: no gate");
        // The cameraman's 709 (event 32783): Reda's repeat under a Reda host (speaker mask 2), else the default.
        let index = r#"{"scripted": {}, "banks": {"cameraman": {"32783": [
            {"masks": [1], "files": ["709_40_oob_0.wav"]}, {"masks": [2], "files": ["709_30_oob_0.wav"]}]}},
            "tuning": {"cameraman": {"32783": {"speaker_gap": 0, "repeat": 20, "repeat_coach": 0, "repeat_reda": 5, "chance": 100}}}}"#;
        let mut s = Speech::new(index, Path::new("speech"), seeded(5)).unwrap();
        let mut cam = |now, host| {
            s.now = now;
            name(s.request(CAMERA_MAN, 709, host))
        };
        assert_eq!(cam(0., REDA).as_deref(), Some("709_30_oob_0.wav"));
        assert_eq!(cam(4., REDA), None);
        assert_eq!(cam(6., REDA).as_deref(), Some("709_30_oob_0.wav"), "Reda's 5 s");
        assert_eq!(cam(30., CAMERA_MAN).as_deref(), Some("709_40_oob_0.wav"));
        assert_eq!(cam(45., CAMERA_MAN), None, "the default 20 s");
    }

    #[test]
    #[ignore = "requires the skate3-career export (SKATE3_CAREER_DIR)"]
    fn the_university_table_resolves_row_by_row() {
        let dir = PathBuf::from(std::env::var_os("SKATE3_CAREER_DIR").expect("set SKATE3_CAREER_DIR")).join("speech");
        let index = std::fs::read_to_string(dir.join("speech.json")).unwrap();
        let mut s = Speech::new(&index, &dir, seeded(3)).unwrap();
        // stage1_traces 1.6, the override applied: ftl hosts None (Reda override), photo_univ_08 / film_univ_05 Reda.
        let rows: &[(u32, u32, u32, Option<(&str, usize)>)] = &[
            (REDA, 8572, NONE, Some(("30_8572_PRO-CHRI_", 2))),
            (REDA, 8575, NONE, Some(("30_8575_", 3))),
            (REDA, 8569, NONE, Some(("30_8569_", 3))),
            (REDA, 8566, NONE, Some(("30_8566_", 2))),
            (REDA, 8564, NONE, Some(("30_8564_", 3))),
            (REDA, 1010, NONE, Some(("1010_30_Reda_wrap_", 7))),
            (REDA, 0, NONE, None),
            (UNKNOWN, 0, NONE, None),
            (REDA, 309, NONE, Some(("309_30_follow_behind_", 13))),
            (REDA, 308, NONE, Some(("308_30_follow_chatter_", 21))),
            (REDA, 310, NONE, Some(("310_30_follow_pass_", 8))),
            (REDA, 1703, NONE, Some(("1703_30_Reda_decline_", 11))),
            (CAMERA_MAN, 1015, REDA, Some(("1015_30_Reda_pickone_", 10))),
            (CAMERA_MAN, 1307, REDA, Some(("1307_30_Reda_start_", 8))),
            (CAMERA_MAN, 709, REDA, Some(("709_30_oob_", 8))),
            (REDA, 1016, REDA, Some(("1016_30_wrap_idea_", 10))),
            (CAMERA_MAN, 1011, REDA, Some(("1011_30_Reda_PC_Win_", 11))),
            (CAMERA_MAN, 0, REDA, None),
            (CAMERA_MAN, 1703, REDA, Some(("1703_30_decline_", 6))),
            (CAMERA_MAN, 712, REDA, Some(("712_30_replay_", 10))),
            (CAMERA_MAN, 701, REDA, Some(("701_30_start_", 10))),
            (CAMERA_MAN, 702, REDA, Some(("702_30_retry_rt3_", 7))),
            (CAMERA_MAN, 711, REDA, Some(("711_30_almost_", 8))),
            (CAMERA_MAN, 705, REDA, Some(("705_30_win_sc1_", 5))),
            (CAMERA_MAN, 801, REDA, Some(("801_30_FilmChalQuit_", 10))),
            (UNKNOWN, 801, REDA, None),
            (CAMERA_MAN, 713, REDA, Some(("713_30_timewarn_", 13))),
            (CAMERA_MAN, 707, REDA, None),
            (CAMERA_MAN, 706, REDA, None),
            (CAMERA_MAN, 701, CAMERA_MAN, Some(("701_40_start_", 31))),
            (CAMERA_MAN, 709, NONE, Some(("709_40_oob_", 15))),
            (speaker("Slappy", NONE), 5033, NONE, None),
            (UNKNOWN, 1307, CAMERA_MAN, None),
        ];
        for &(character, id, host, expect) in rows {
            s.now += 1000.;
            let Some((prefix, takes)) = expect else {
                assert_eq!(s.request(character, id, host), None, "{character}:{id}");
                continue;
            };
            let mut seen = BTreeSet::new();
            for _ in 0..takes * 2 {
                s.now += 1000.;
                let file = name(s.request(character, id, host)).unwrap_or_else(|| panic!("{character}:{id} plays"));
                assert!(file.starts_with(prefix), "{character}:{id} played {file}");
                seen.insert(file);
                s.finished(character, id);
            }
            assert_eq!(seen.len(), takes, "{character}:{id}");
        }
    }
}
