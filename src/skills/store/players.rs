//! Joining, leaving, saving and changing players.

use super::*;

impl Skills {
    /// Whether a player is here, was here before, or is at least known to the server. In offline
    /// mode every name has an id, so without this a typing error would make a file.
    pub fn is_known(&self, player: Uuid) -> bool {
        self.store.get(player).is_some()
            || self.store.path(player).exists()
            || OfflinePlayer::of(player).name().is_ok_and(|n| n.is_some())
    }

    /// A player joins: their file is read, then their stats start to work.
    pub fn join(self: &Arc<Self>, player: Uuid, name: &str) {
        let data = self.store.entry(player, true);
        *lock(&data.show) = Show::default();
        *lock(&data.allowed) = None;
        if enter(&data, name) {
            // Left a moment ago and still in memory.
            return;
        }
        let (skills, name) = (Arc::clone(self), name.to_owned());
        let started = scheduler::run_async(move || {
            let _ = skills.store.load(&data, &skills.slots, &skills.config());
            enter(&data, &name);
            if data.is_online() {
                skills.refresh_soon(player);
            } else {
                skills.save(&data);
                skills.store.release(&data);
            }
        });
        if let Err(e) = started {
            warn!("could not load a player: {e}");
        }
    }

    /// A player leaves: the file is written if something changed.
    pub fn leave(self: &Arc<Self>, player: Uuid) {
        let Some(data) = self.store.get(player) else {
            return;
        };
        data.online.store(false, Ordering::Release);
        // Ends the boss bar and the timer.
        let show = std::mem::take(&mut *lock(&data.show));
        show.stop();
        if data.is_dirty() {
            let skills = Arc::clone(self);
            let _ = scheduler::run_async(move || {
                skills.save(&data);
                skills.store.release(&data);
            });
        } else if lock(&data.kept).state != State::Loading {
            self.store.release(&data);
        }
    }

    pub(super) fn save(&self, data: &PlayerData) {
        if let Some(values) = self.store.save(data, &self.slots) {
            self.board.note(self, data.uuid, &values);
        }
    }

    /// Saves everyone who changed. Off the tick, except when the server stops.
    pub fn save_all(&self) {
        for data in self.store.everybody() {
            self.save(&data);
            if !data.is_online() {
                self.store.release(&data);
            }
        }
    }

    /// The server stops: reads what a player gained before their file was read, then saves all.
    pub fn finish(&self) {
        let config = self.config();
        for data in self.store.everybody() {
            let waits = {
                let kept = lock(&data.kept);
                kept.state == State::Loading && !kept.early.is_empty()
            };
            if waits {
                let _ = self.store.load(&data, &self.slots, &config);
            }
        }
        self.save_all();
    }

    /// The numbers of any player, as they are in memory or saved. Changes nothing. Reads
    /// files, so it must run off the tick.
    pub(in crate::skills) fn snapshot(&self, player: Uuid) -> Result<Values, String> {
        let data = self.store.entry(player, false);
        let loaded = self.store.load(&data, &self.slots, &self.config());
        let values = loaded.map(|()| lock(&data.kept).values.clone());
        self.store.release(&data);
        values
    }

    /// Changes the numbers of any player, online or not, and saves those who are not. Reads
    /// files, so it must run off the tick.
    pub fn change<R>(
        self: &Arc<Self>,
        player: Uuid,
        f: impl FnOnce(&mut Values, &Config) -> R,
    ) -> Result<R, String> {
        let config = self.config();
        let data = self.store.entry(player, false);
        if let Err(e) = self.store.load(&data, &self.slots, &config) {
            self.store.release(&data);
            return Err(e);
        }
        let result = {
            let mut kept = lock(&data.kept);
            f(&mut kept.values, &config)
        };
        data.touch();
        if data.is_online() {
            self.refresh_soon(player);
        } else {
            self.save(&data);
            self.store.release(&data);
        }
        Ok(result)
    }
}
