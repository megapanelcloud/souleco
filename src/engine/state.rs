//! The methods of [`PlayerState`].

use super::*;

impl PlayerState {
    pub(super) fn new(uuid: Uuid, sources: usize) -> PlayerState {
        PlayerState {
            uuid,
            found: Mutex::new(vec![Vec::new(); sources]),
            temporary: Mutex::default(),
            ending: Mutex::default(),
            active: RwLock::default(),
            cooldowns: Mutex::default(),
            counters: Mutex::default(),
            attributes: Mutex::default(),
            tasks: Mutex::default(),
            polling: Mutex::default(),
            breaking: Mutex::default(),
            moved: Mutex::default(),
            clicked: Mutex::default(),
            softened: AtomicU32::new(0),
            thrown: Mutex::default(),
        }
    }

    /// Remembers what is active for a trident that leaves the hand; the oldest one is forgotten.
    pub(super) fn throws(&self, projectile: Uuid, set: Arc<ActiveSet>) {
        const KEPT: usize = 4;
        let mut thrown = lock(&self.thrown);
        if thrown.len() >= KEPT {
            thrown.pop_front();
        }
        thrown.push_back((util::id(projectile), set));
    }

    pub(super) fn thrown(&self, projectile: Uuid) -> Option<Arc<ActiveSet>> {
        let id = util::id(projectile);
        lock(&self.thrown).iter().find(|(p, _)| *p == id).map(|(_, set)| Arc::clone(set))
    }

    /// What is active now.
    #[must_use]
    pub fn active(&self) -> Arc<ActiveSet> {
        Arc::clone(&read(&self.active))
    }

    /// Whether a hit is one the player is still safe from. The server compares a hit with what the
    /// last one dealt; after effects made that smaller, equal hits (a slime touches every tick)
    /// would all seem to be stronger ones and count again.
    pub(super) fn is_repeated(&self, ctx: &Ctx<'_>, amount: f32) -> bool {
        let last = f32::from_bits(self.softened.load(Ordering::Relaxed));
        if last <= 0.0 || amount > last {
            return false;
        }
        let me = ctx.entity(self.uuid);
        me.no_damage_ticks().is_ok_and(|left| left * 2 > me.max_no_damage_ticks().unwrap_or(20))
    }

    /// Notes what a hit had dealt without effects, if they made it smaller.
    pub(super) fn note_hit(&self, before: f32, after: f32) {
        let bits = if after < before { before.to_bits() } else { 0 };
        self.softened.store(bits, Ordering::Relaxed);
    }

    /// Notes blocks the plugin is about to break for the player.
    pub fn expect_breaks(&self, blocks: impl IntoIterator<Item = BlockPos>) {
        let now = Instant::now();
        let mut breaking = lock(&self.breaking);
        breaking.retain(|(_, at)| now.duration_since(*at) < Duration::from_secs(5));
        breaking.extend(blocks.into_iter().map(|b| (util::spot(b), now)));
    }

    /// Whether the plugin breaks this block for the player.
    #[must_use]
    pub fn is_synthetic(&self, pos: BlockPos) -> bool {
        lock(&self.breaking)
            .iter()
            .any(|(p, at)| *p == util::spot(pos) && at.elapsed() < Duration::from_secs(5))
    }

    /// The block's events are over.
    pub fn finish_break(&self, pos: BlockPos) {
        lock(&self.breaking).retain(|(p, _)| *p != util::spot(pos));
    }
}
