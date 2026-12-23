//! The leaderboard.
//!
//! One line per player in `data/skills/ranking.txt` holds the levels of all players, so a ranking
//! needs no player files. Rankings are made in the background when someone asks and the last ones
//! are old, and keep only the first players of each skill in memory. Players whose files are newer
//! than the list (a crash, an edit) are read again at the first ranking after a start.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Write as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

use soulshale_plugin::prelude::*;
use soulshale_plugin::warn;

use crate::core::util::{FastMap, Id, id, lock, parse_uuid, read, uuid_text, write};
use crate::skills::Skills;
use crate::skills::data::{Names, Values};

const HEAD: &str = "souleco-skills-ranking 1";

/// The levels of a player.
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    name: Box<str>,
    /// By slot of the skill.
    levels: Vec<u32>,
}

impl Row {
    fn of(values: &Values) -> Row {
        Row { name: values.name.clone(), levels: values.skills.iter().map(|p| p.level).collect() }
    }

    fn is_empty(&self) -> bool {
        self.levels.iter().all(|l| *l == 0)
    }

    /// Whether both have the same name and levels; missing ones are 0.
    fn is_same(&self, other: &Row) -> bool {
        let level = |row: &Row, slot: usize| row.levels.get(slot).copied().unwrap_or(0);
        let slots = self.levels.len().max(other.levels.len());
        self.name == other.name && (0..slots).all(|s| level(self, s) == level(other, s))
    }
}

/// A place in a ranking.
#[derive(Clone, Debug, PartialEq)]
pub struct Rank {
    /// The player.
    pub player: Id,
    /// Their name.
    pub name: Arc<str>,
    /// Their level.
    pub level: u32,
}

/// The rankings.
#[derive(Default)]
pub struct Tops {
    /// By the sum of all levels.
    total: Vec<Rank>,
    /// By skill slot.
    skills: Vec<Vec<Rank>>,
}

impl Tops {
    /// The ranking of a skill, or of all levels together.
    #[must_use]
    pub fn list(&self, skill: Option<usize>) -> &[Rank] {
        match skill {
            Some(slot) => self.skills.get(slot).map_or(&[], Vec::as_slice),
            None => &self.total,
        }
    }

    /// The place of a player, from 1.
    #[must_use]
    pub fn of(&self, player: Uuid, skill: Option<usize>) -> Option<usize> {
        self.list(skill).iter().position(|r| r.player == id(player)).map(|i| i + 1)
    }
}

/// Collects the first players of a ranking without keeping all.
struct Best {
    size: usize,
    list: Vec<Rank>,
}

impl Best {
    fn add(&mut self, player: Id, name: &Arc<str>, level: u32) {
        if level == 0 {
            return;
        }
        self.list.push(Rank { player, name: Arc::clone(name), level });
        if self.list.len() >= self.size * 2 {
            self.cut();
        }
    }

    fn cut(&mut self) {
        self.list.sort_by(|a, b| b.level.cmp(&a.level).then_with(|| a.name.cmp(&b.name)));
        self.list.truncate(self.size);
    }

    fn done(mut self) -> Vec<Rank> {
        self.cut();
        self.list.shrink_to_fit();
        self.list
    }
}

/// The list of all players and the rankings made from it.
pub struct Board {
    path: PathBuf,
    /// Players whose line is out of date.
    changed: Mutex<FastMap<Id, Row>>,
    tops: RwLock<Arc<Tops>>,
    /// When the rankings were made.
    made: Mutex<Option<Instant>>,
    working: AtomicBool,
    /// Whether the files newer than the list were read since the start. Held while the list is
    /// read and written, which only background work and the shutdown do.
    caught_up: Mutex<bool>,
}

/// Reads a line: the player, the levels in the order of the head, the name.
fn parse_line(line: &str, slots: &[Option<usize>]) -> Option<(Id, Row)> {
    let mut parts = line.splitn(3, ' ');
    let player = id(parse_uuid(parts.next()?)?);
    let mut levels = vec![0; slots.iter().flatten().max().map_or(0, |m| m + 1)];
    for (slot, level) in slots.iter().zip(parts.next()?.split(',')) {
        if let Some(place) = slot.and_then(|s| levels.get_mut(s)) {
            *place = level.parse().ok()?;
        }
    }
    Some((player, Row { name: parts.next()?.into(), levels }))
}

fn write_line(out: &mut impl std::io::Write, player: Id, row: &Row, skills: usize) -> std::io::Result<()> {
    write!(out, "{} ", uuid_text(Uuid::from_u128(player)))?;
    for slot in 0..skills {
        let level = row.levels.get(slot).copied().unwrap_or(0);
        write!(out, "{}{level}", if slot == 0 { "" } else { "," })?;
    }
    writeln!(out, " {}", row.name.replace(char::is_control, ""))
}

impl Board {
    /// A leaderboard with its list in a file.
    #[must_use]
    pub fn new(path: PathBuf) -> Board {
        Board {
            path,
            changed: Mutex::default(),
            tops: RwLock::default(),
            made: Mutex::default(),
            working: AtomicBool::new(false),
            caught_up: Mutex::new(false),
        }
    }

    /// Notes the levels of a player whose file was written.
    pub fn note(&self, skills: &Skills, player: Uuid, values: &Values) {
        if skills.config().settings.board {
            lock(&self.changed).insert(id(player), Row::of(values));
        }
    }

    /// The rankings. If they are old, new ones are made in the background for the next time.
    pub fn tops(&self, skills: &Skills) -> Arc<Tops> {
        let config = skills.config();
        let age = Duration::from_secs(config.settings.board_age);
        let old = lock(&self.made).is_none_or(|at| at.elapsed() >= age);
        if old && config.settings.board && !self.working.swap(true, Ordering::AcqRel) {
            let source = skills.me.upgrade();
            let started = source.ok_or(()).and_then(|skills| {
                scheduler::run_async(move || {
                    skills.board.make(&skills);
                    skills.board.working.store(false, Ordering::Release);
                })
                .map_err(|_| ())
            });
            if started.is_err() {
                self.working.store(false, Ordering::Release);
            }
        }
        Arc::clone(&read(&self.tops))
    }

    /// The rankings, made now if they are old. Off the tick only.
    pub fn now(&self, skills: &Skills) -> Arc<Tops> {
        let age = Duration::from_secs(skills.config().settings.board_age);
        if lock(&self.made).is_none_or(|at| at.elapsed() >= age) {
            self.make(skills);
        }
        Arc::clone(&read(&self.tops))
    }

    /// Writes the changed players into the list, if there are any.
    pub fn keep(&self, skills: &Skills) {
        if !lock(&self.changed).is_empty() {
            self.make(skills);
        }
    }

    /// Reads the list of all players again from their files at the next ranking.
    pub fn forget(&self) {
        let mut caught_up = lock(&self.caught_up);
        *caught_up = false;
        let _ = fs::remove_file(&self.path);
        *lock(&self.made) = None;
    }

    /// Makes the rankings now. Reads and writes files, so it must run off the tick.
    pub fn make(&self, skills: &Skills) {
        let mut caught_up = lock(&self.caught_up);
        let mut fresh = if *caught_up { FastMap::default() } else { self.newer(skills) };
        fresh.extend(std::mem::take(&mut *lock(&self.changed)));
        for data in skills.store.everybody() {
            if let Some(row) = data.values(Row::of) {
                fresh.insert(id(data.uuid), row);
            }
        }
        let config = skills.config();
        let counted: Vec<bool> =
            (0..skills.slots.skills.all().len()).map(|slot| config.skill(slot).is_some()).collect();
        match self.merge(&skills.slots.skills, &counted, config.settings.board_size, &fresh) {
            Ok(tops) => {
                *caught_up = true;
                *write(&self.tops) = Arc::new(tops);
            }
            Err(e) => {
                warn!("could not update {}: {e}", self.path.display());
                let mut changed = lock(&self.changed);
                for (player, row) in fresh {
                    changed.entry(player).or_insert(row);
                }
            }
        }
        *lock(&self.made) = Some(Instant::now());
    }

    /// The players whose files are newer than the list; all of them without a list.
    fn newer(&self, skills: &Skills) -> FastMap<Id, Row> {
        let list = fs::metadata(&self.path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        let mut out = FastMap::default();
        for player in skills.store.saved() {
            let path = skills.store.path(player);
            // Times are only as fine as the file system keeps them.
            let newer = fs::metadata(&path)
                .and_then(|m| m.modified())
                .is_ok_and(|at| at + Duration::from_secs(2) >= list);
            if newer
                && let Ok(text) = crate::core::files::read_text(&path)
                && let Ok(values) = Values::parse(&text, &skills.slots)
            {
                out.insert(id(player), Row::of(&values));
            }
        }
        out
    }

    /// Goes through the list line by line, writes it anew with the fresh lines and collects the
    /// rankings on the way.
    fn merge(
        &self,
        names: &Names,
        counted: &[bool],
        size: usize,
        fresh: &FastMap<Id, Row>,
    ) -> std::io::Result<Tops> {
        let old = match File::open(&self.path) {
            Ok(file) => Some(BufReader::new(file)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if let Some(folder) = self.path.parent() {
            fs::create_dir_all(folder)?;
        }
        let temp = self.path.with_extension("tmp");
        let mut out = BufWriter::new(File::create(&temp)?);
        let mut lines = old.into_iter().flat_map(std::io::BufRead::lines).map_while(std::io::Result::ok);
        let head = lines.next().unwrap_or_default();
        // The head names the columns, so that the list outlives changes of the configuration.
        let slots: Vec<Option<usize>> = match head.strip_prefix(HEAD) {
            Some(ids) => ids.trim().split(',').map(|n| names.slot(n)).collect(),
            None => Vec::new(),
        };
        let all = names.all();
        writeln!(out, "{HEAD} {}", all.join(","))?;
        let best = || Best { size, list: Vec::new() };
        let mut total = best();
        let mut skills: Vec<Best> = all.iter().map(|_| best()).collect();
        let mut differs = head != format!("{HEAD} {}", all.join(","));
        let mut same = 0;
        let mut add = |player: Id, row: &Row| -> std::io::Result<()> {
            if row.is_empty() {
                return Ok(());
            }
            let name: Arc<str> = Arc::from(&*row.name);
            let mut sum = 0u32;
            let levels = row.levels.iter().zip(&mut skills).zip(counted);
            for ((level, best), _) in levels.filter(|(_, counted)| **counted) {
                sum = sum.saturating_add(*level);
                best.add(player, &name, *level);
            }
            total.add(player, &name, sum);
            write_line(&mut out, player, row, all.len())
        };
        for (player, row) in lines.filter_map(|l| parse_line(&l, &slots)) {
            match fresh.get(&player) {
                Some(new) if new.is_same(&row) => same += 1,
                Some(_) => differs = true,
                None => add(player, &row)?,
            }
        }
        for (player, row) in fresh {
            add(*player, row)?;
        }
        differs |= same != fresh.values().filter(|r| !r.is_empty()).count();
        if differs {
            out.flush()?;
            out.get_ref().sync_data()?;
            fs::rename(&temp, &self.path)?;
        } else {
            drop(out);
            fs::remove_file(&temp)?;
        }
        Ok(Tops { total: total.done(), skills: skills.into_iter().map(Best::done).collect() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, levels: &[u32]) -> Row {
        Row { name: name.into(), levels: levels.to_vec() }
    }

    fn names(tops: &Tops, skill: Option<usize>) -> Vec<(String, u32)> {
        tops.list(skill).iter().map(|r| (r.name.to_string(), r.level)).collect()
    }

    #[test]
    fn keeps_and_ranks() {
        let dir = std::env::temp_dir().join(format!("souleco-board-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let board = Board::new(dir.join("ranking.txt"));
        let skills = Names::default();
        skills.slot("mining").unwrap();
        skills.slot("combat").unwrap();
        let mut fresh = FastMap::default();
        fresh.insert(1, row("Ann", &[3, 1]));
        fresh.insert(2, row("Bob the 2nd", &[2]));
        fresh.insert(3, row("Nobody", &[0, 0]));
        board.merge(&skills, &[true, true], 10, &fresh).unwrap();
        // A later start: other slots, one player changed, one skill not configured any more.
        let later = Names::default();
        for n in ["fishing", "combat", "mining"] {
            later.slot(n).unwrap();
        }
        let mut fresh = FastMap::default();
        fresh.insert(4, row("Cem", &[9, 0, 3]));
        let tops = board.merge(&later, &[false, true, true], 10, &fresh).unwrap();
        assert_eq!(names(&tops, None), [("Ann".into(), 4), ("Cem".into(), 3), ("Bob the 2nd".into(), 2)]);
        assert_eq!(names(&tops, Some(2)), [("Ann".into(), 3), ("Cem".into(), 3), ("Bob the 2nd".into(), 2)]);
        assert!(names(&tops, Some(0)).is_empty() && names(&tops, Some(7)).is_empty());
        assert_eq!(tops.of(Uuid::from_u128(4), Some(2)), Some(2));
        assert_eq!(tops.of(Uuid::from_u128(3), None), None);
        // What is not configured now is still in the list.
        let text = fs::read_to_string(dir.join("ranking.txt")).unwrap();
        assert!(text.starts_with("souleco-skills-ranking 1 fishing,combat,mining\n"), "{text}");
        assert!(text.contains(" 9,0,3 Cem\n") && !text.contains("Nobody"), "{text}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_only_the_best() {
        let mut best = Best { size: 3, list: Vec::new() };
        for i in 0..100u32 {
            best.add(u128::from(i), &Arc::from(format!("p{i}")), (i * 37) % 101);
        }
        let done = best.done();
        assert_eq!(done.iter().map(|r| r.level).collect::<Vec<_>>(), [100, 99, 98]);
    }
}
