//! The players in memory and their files, `data/skills/<uuid>.yml`.
//!
//! A player is in memory from joining until they have left and their file is written. Someone who
//! comes back before that finds their numbers there, so no file is read while one is written.
//! Experience gained before the file is read is kept and added. A file that cannot be read is
//! never written over.

use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{OfflinePlayer, error, warn};

use crate::core::files;
use crate::core::util::{FastMap, Id, id, lock, parse_uuid, read, uuid_text, write};
use crate::skills::Skills;
use crate::skills::config::{Config, Skill};
use crate::skills::data::{Progress, Slots, Values, at};
use crate::skills::show::Show;

mod players;

/// How far the file of a player is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Not read yet.
    #[default]
    Loading,
    /// Read; changes are saved.
    Ready,
    /// It is there but could not be read. Nothing is saved.
    Broken,
}

/// The numbers of a player and what waits for them.
#[derive(Default)]
pub struct Kept {
    /// How far the file is.
    pub state: State,
    /// The numbers, empty before [`State::Ready`].
    pub values: Values,
    /// Experience by skill gained while the file was read.
    early: Vec<f64>,
}

/// What the permissions of a player said a moment ago.
#[derive(Clone, Copy, Debug)]
pub struct Allowed {
    /// The multiplier of experience.
    pub multiplier: f64,
    /// When it was asked.
    pub at: Instant,
}

/// A player in memory.
pub struct PlayerData {
    /// The player.
    pub uuid: Uuid,
    /// The numbers.
    pub kept: Mutex<Kept>,
    /// What is about to be shown.
    pub show: Mutex<Show>,
    /// What permissions give.
    pub allowed: Mutex<Option<Allowed>>,
    online: AtomicBool,
    dirty: AtomicBool,
    /// Held while the file is read or written, so that the last write has the last numbers.
    /// Only background work and the shutdown take it.
    file: Mutex<()>,
}

impl PlayerData {
    fn new(uuid: Uuid) -> PlayerData {
        PlayerData {
            uuid,
            kept: Mutex::default(),
            show: Mutex::default(),
            allowed: Mutex::default(),
            online: AtomicBool::new(false),
            dirty: AtomicBool::new(false),
            file: Mutex::default(),
        }
    }

    /// Whether the player is on the server.
    #[must_use]
    pub fn is_online(&self) -> bool {
        self.online.load(Ordering::Acquire)
    }

    /// Notes that the numbers must be saved.
    pub fn touch(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::Acquire)
    }

    /// Reads the numbers; `None` while the file is not read.
    pub fn values<R>(&self, f: impl FnOnce(&Values) -> R) -> Option<R> {
        let kept = lock(&self.kept);
        (kept.state == State::Ready).then(|| f(&kept.values))
    }

    /// Adds experience and gives the rewards of new levels. Returns the level before and after,
    /// `None` when the player is not ready and it was kept for later.
    pub fn gain(&self, skill: &Skill, amount: f64) -> Option<(u32, u32)> {
        let mut kept = lock(&self.kept);
        let levels = match kept.state {
            State::Ready => add(&mut kept.values, skill, amount),
            State::Loading => {
                if let Some(sum) = at(&mut kept.early, skill.slot, 0.0) {
                    *sum += amount;
                }
                return None;
            }
            State::Broken => return None,
        };
        drop(kept);
        self.touch();
        Some(levels)
    }
}

/// What starts anew each time a player joins; whether their numbers are ready.
fn enter(data: &PlayerData, name: &str) -> bool {
    let mut kept = lock(&data.kept);
    if kept.state != State::Ready {
        return false;
    }
    kept.values.name = name.into();
    // Missing magic is filled with what players join with.
    kept.values.magic.clear();
    true
}

/// Adds experience to a skill, with the rewards of new levels.
pub fn add(values: &mut Values, skill: &Skill, amount: f64) -> (u32, u32) {
    let before = values.skill(skill.slot);
    let (level, xp) = skill.curve.add(before.level, before.xp, amount);
    values.set_skill(skill.slot, Progress { level, xp });
    if level != before.level {
        for reward in &skill.rewards {
            values.add_base(reward.slot, reward.total(level).saturating_sub(reward.total(before.level)));
        }
    }
    (before.level, level)
}

/// Makes the base levels of stats and effects what the levels of the skills give.
pub fn recount(values: &mut Values, config: &Config) {
    values.base.clear();
    for skill in config.skills() {
        let level = values.skill(skill.slot).level;
        for reward in &skill.rewards {
            values.add_base(reward.slot, reward.total(level));
        }
    }
}

/// Forgets every level.
pub fn reset(values: &mut Values) {
    values.skills.clear();
    values.base.clear();
}

/// The players in memory.
pub struct Store {
    dir: PathBuf,
    all: RwLock<FastMap<Id, Arc<PlayerData>>>,
}

impl Store {
    /// Players with their files in a folder.
    #[must_use]
    pub fn new(dir: PathBuf) -> Store {
        Store { dir, all: RwLock::default() }
    }

    /// A player in memory.
    #[must_use]
    pub fn get(&self, player: Uuid) -> Option<Arc<PlayerData>> {
        read(&self.all).get(&id(player)).cloned()
    }

    /// Everybody in memory.
    #[must_use]
    pub fn everybody(&self) -> Vec<Arc<PlayerData>> {
        read(&self.all).values().cloned().collect()
    }

    /// The players who have a file.
    #[must_use]
    pub fn saved(&self) -> Vec<Uuid> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries.flatten().filter_map(|e| parse_uuid(e.file_name().to_str()?.strip_suffix(".yml")?)).collect()
    }

    /// The file of a player.
    pub fn path(&self, player: Uuid) -> PathBuf {
        self.dir.join(format!("{}.yml", uuid_text(player)))
    }

    /// The player, new in memory if needed.
    fn entry(&self, player: Uuid, joins: bool) -> Arc<PlayerData> {
        let mut all = write(&self.all);
        let data = all.entry(id(player)).or_insert_with(|| Arc::new(PlayerData::new(player)));
        if joins {
            // Under the lock, so that nobody takes them out of memory at the same moment.
            data.online.store(true, Ordering::Release);
        }
        Arc::clone(data)
    }

    /// Reads the file of a player, unless that is done already.
    fn load(&self, data: &PlayerData, slots: &Slots, config: &Config) -> Result<(), String> {
        let _file = lock(&data.file);
        match lock(&data.kept).state {
            State::Ready => return Ok(()),
            State::Broken => return Err("the file cannot be read".to_owned()),
            State::Loading => {}
        }
        let read = self.read(data.uuid, slots);
        let mut kept = lock(&data.kept);
        let early = std::mem::take(&mut kept.early);
        let (state, values) = match read {
            Ok(values) => (State::Ready, values),
            Err(e) => {
                kept.state = State::Broken;
                return Err(e);
            }
        };
        (kept.state, kept.values) = (state, values);
        for (slot, amount) in early.into_iter().enumerate().filter(|(_, a)| *a > 0.0) {
            if let Some(skill) = config.skill(slot) {
                add(&mut kept.values, skill, amount);
                data.touch();
            }
        }
        Ok(())
    }

    fn read(&self, player: Uuid, slots: &Slots) -> Result<Values, String> {
        let path = self.path(player);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Values::default()),
            Err(e) => {
                error!("could not read {}: {e}; the skills of this player are not saved", path.display());
                return Err(e.to_string());
            }
        };
        let text = String::from_utf8(bytes).map_err(|e| e.to_string());
        match text.and_then(|t| Values::parse(&t, slots)) {
            Ok(values) => Ok(values),
            Err(e) => {
                // Kept aside: an admin may repair it, and the player goes on with a new file.
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
                let aside = path.with_extension(format!("broken-{now}"));
                match std::fs::rename(&path, &aside) {
                    Ok(()) => {
                        error!(
                            "{} is damaged ({e}); it is now {} and the player starts anew",
                            path.display(),
                            aside.display()
                        );
                        Ok(Values::default())
                    }
                    Err(why) => {
                        error!(
                            "{} is damaged ({e}) and could not be moved ({why}); the skills of this player are not saved",
                            path.display()
                        );
                        Err(e)
                    }
                }
            }
        }
    }

    /// Writes the file of a player if something changed. Returns the numbers if it did.
    fn save(&self, data: &PlayerData, slots: &Slots) -> Option<Values> {
        let _file = lock(&data.file);
        if !data.dirty.swap(false, Ordering::AcqRel) {
            return None;
        }
        let values = data.values(Values::clone)?;
        let path = self.path(data.uuid);
        // Someone who only looked around needs no file.
        if values.is_blank() && !path.exists() {
            return Some(values);
        }
        if let Err(e) = files::write_atomic(&path, values.to_text(slots).as_bytes()) {
            data.touch();
            error!("could not save {}: {e}", path.display());
            return None;
        }
        Some(values)
    }

    /// Takes a player who left out of memory once everything is saved.
    fn release(&self, data: &Arc<PlayerData>) {
        let mut all = write(&self.all);
        let key = id(data.uuid);
        // Two handles are the map's and the caller's. With another one someone still works with
        // the numbers; the next round of saving comes back to it.
        let unused = all.get(&key).is_some_and(|d| {
            Arc::ptr_eq(d, data) && !d.is_online() && !d.is_dirty() && Arc::strong_count(d) <= 2
        });
        if unused {
            all.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::yaml::Node;
    use crate::skills::curve::{Curve, Reward};

    fn skill(slot: usize, reward: usize) -> Skill {
        let yaml = "xp-requirements: [10, 20, 30]\nlevels: 2";
        let node = Node::parse(yaml).unwrap();
        Skill {
            slot,
            id: "mining".to_owned(),
            name_id: 1,
            name: String::new(),
            description: crate::skills::config::Described::default(),
            place: crate::skills::config::Place::default(),
            lore: Vec::new(),
            level_title: None,
            hidden: false,
            curve: Curve::parse(&node).unwrap(),
            rewards: vec![Reward::parse(&node, reward)],
            level_up: Vec::new(),
            messages: Vec::new(),
        }
    }

    fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("souleco-skills-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store::new(dir)
    }

    const BOB: Uuid = Uuid { hi: 7, lo: 9 };

    #[test]
    fn saves_and_loads() {
        let (store, slots, config) = (store("round"), Slots::default(), Config::default());
        let mining = skill(slots.skills.slot("mining").unwrap(), slots.levels.slot("defense").unwrap());
        let data = store.entry(BOB, true);
        // Not read yet: nothing counts, nothing is written.
        assert_eq!(data.gain(&mining, 3.0), None);
        assert!(store.save(&data, &slots).is_none());
        store.load(&data, &slots, &config).unwrap();
        assert_eq!(data.gain(&mining, 35.0), Some((0, 2)));
        assert!(store.save(&data, &slots).is_some());
        assert!(store.save(&data, &slots).is_none(), "nothing changed since");
        // Online players stay in memory, others go once they are saved.
        store.release(&data);
        assert!(store.get(BOB).is_some());
        data.online.store(false, Ordering::Release);
        data.touch();
        store.release(&data);
        assert!(store.get(BOB).is_some(), "unsaved");
        store.save(&data, &slots);
        store.release(&data);
        assert!(store.get(BOB).is_none());
        drop(data);
        let data = store.entry(BOB, true);
        store.load(&data, &slots, &config).unwrap();
        assert_eq!(data.values(|v| (v.skill(0), v.base(0))), Some((Progress { level: 2, xp: 5.0 }, 4)));
        assert_eq!(store.saved().len(), 1);
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn keeps_damaged_files_aside() {
        let (store, slots, config) = (store("broken"), Slots::default(), Config::default());
        std::fs::create_dir_all(&store.dir).unwrap();
        std::fs::write(store.path(BOB), "version: 1\nskills: {mining: {lev").unwrap();
        let data = store.entry(BOB, true);
        store.load(&data, &slots, &config).unwrap();
        assert_eq!(lock(&data.kept).state, State::Ready);
        let left: Vec<String> = std::fs::read_dir(&store.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(left.len() == 1 && left[0].contains(".broken-"), "{left:?}");
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn never_writes_over_a_file_it_could_not_read() {
        let (store, slots, config) = (store("io"), Slots::default(), Config::default());
        // A folder in its place cannot be read as a file.
        std::fs::create_dir_all(store.path(BOB)).unwrap();
        let data = store.entry(BOB, true);
        assert!(store.load(&data, &slots, &config).is_err());
        assert_eq!(data.gain(&skill(0, 0), 100.0), None);
        data.touch();
        assert!(store.save(&data, &slots).is_none());
        assert!(store.path(BOB).is_dir());
        let _ = std::fs::remove_dir_all(&store.dir);
    }

    #[test]
    fn many_quick_visits_lose_nothing() {
        let (store, slots, config) =
            (Arc::new(store("race")), Arc::new(Slots::default()), Arc::new(Config::default()));
        let mining = Arc::new(skill(slots.skills.slot("mining").unwrap(), 0));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let (store, slots, config, mining) =
                    (Arc::clone(&store), Arc::clone(&slots), Arc::clone(&config), Arc::clone(&mining));
                std::thread::spawn(move || {
                    for _ in 0..100 {
                        // The way a change of a player who is not online goes.
                        let data = store.entry(BOB, false);
                        store.load(&data, &slots, &config).unwrap();
                        add(&mut lock(&data.kept).values, &mining, 1.0);
                        data.touch();
                        store.save(&data, &slots);
                        store.release(&data);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let data = store.entry(BOB, false);
        store.load(&data, &slots, &config).unwrap();
        // 60 of the 400 went into three levels.
        assert_eq!(data.values(|v| v.skill(0)), Some(Progress { level: 3, xp: 340.0 }));
        let _ = std::fs::remove_dir_all(&store.dir);
    }
}
