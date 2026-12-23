//! Small helpers: a fast random generator, a cheap hasher, geometry and number texts.

use std::cell::Cell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use soulshale_plugin::{BlockPos, Uuid, Vec3};

/// Locks a mutex; a poisoned one keeps working (its data is plain values).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Read-locks; see [`lock`].
pub fn read<T>(m: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    m.read().unwrap_or_else(PoisonError::into_inner)
}

/// Write-locks; see [`lock`].
pub fn write<T>(m: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    m.write().unwrap_or_else(PoisonError::into_inner)
}

/// A hasher for keys that are random or small integers already (UUIDs, registry keys, packed
/// positions): a multiply and a rotate per word instead of `SipHash`.
#[derive(Clone, Copy, Default)]
pub struct FastHasher(u64);

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.write_u64(u64::from_le_bytes(word));
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(u64::from(v));
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(u64::from(v));
    }
    fn write_i32(&mut self, v: i32) {
        self.write_u64(u64::from(v.cast_unsigned()));
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
        self.0 ^= self.0 >> 32;
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

/// A map with [`FastHasher`].
pub type FastMap<K, V> = HashMap<K, V, BuildHasherDefault<FastHasher>>;
/// A set with [`FastHasher`].
pub type FastSet<K> = std::collections::HashSet<K, BuildHasherDefault<FastHasher>>;

thread_local! {
    static RNG: Cell<u64> = Cell::new(seed());
}

fn seed() -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    let here = 0u8;
    // The address of a stack value tells threads started at once apart.
    (nanos ^ (std::ptr::from_ref(&here) as u64).rotate_left(32)) | 1
}

/// The next 64 random bits of this thread (xorshift*; not for secrets).
pub fn random_u64() -> u64 {
    RNG.with(|rng| {
        let mut x = rng.get();
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        rng.set(x);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    })
}

/// A random number in `0.0..1.0`.
#[allow(clippy::cast_precision_loss, reason = "53 bits fit")]
pub fn random() -> f64 {
    (random_u64() >> 11) as f64 / (1u64 << 53) as f64
}

/// A random index below `len`; 0 for an empty range.
#[allow(clippy::cast_possible_truncation, reason = "below len")]
pub fn random_index(len: usize) -> usize {
    if len == 0 { 0 } else { (random_u64() % len as u64) as usize }
}

/// Whether a chance in percent hits. 100 and more always, 0 and less never.
pub fn roll(percent: f64) -> bool {
    percent >= 100.0 || (percent > 0.0 && random() * 100.0 < percent)
}

/// A decimal amount as a whole number, the fraction as the chance of one more: 2.3 is 2, and 3
/// in 30 of 100 cases.
#[allow(clippy::cast_possible_truncation, reason = "clamped")]
pub fn round_random(value: f64) -> i64 {
    let value = value.clamp(-1e15, 1e15);
    let floor = value.floor();
    floor as i64 + i64::from(random() < value - floor)
}

/// The middle of a block.
#[must_use]
pub fn center(pos: BlockPos) -> Vec3 {
    Vec3 { x: f64::from(pos.x) + 0.5, y: f64::from(pos.y) + 0.5, z: f64::from(pos.z) + 0.5 }
}

/// The block a position is in.
#[must_use]
#[allow(clippy::cast_possible_truncation, reason = "world coordinates fit")]
pub fn block_at(pos: Vec3) -> BlockPos {
    BlockPos { x: pos.x.floor() as i32, y: pos.y.floor() as i32, z: pos.z.floor() as i32 }
}

/// The distance of two positions.
#[must_use]
pub fn distance(a: Vec3, b: Vec3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

/// A UUID as a map key: the server's own type cannot be compared.
pub type Id = u128;

/// The key of a UUID.
#[must_use]
pub const fn id(uuid: Uuid) -> Id {
    uuid.to_u128()
}

/// Whether two UUIDs are the same.
#[must_use]
pub const fn is(a: Uuid, b: Uuid) -> bool {
    a.hi == b.hi && a.lo == b.lo
}

/// A block position as a map key.
pub type Spot = (i32, i32, i32);

/// The key of a block position.
#[must_use]
pub const fn spot(pos: BlockPos) -> Spot {
    (pos.x, pos.y, pos.z)
}

/// The positions of a box in the order of the server's block arrays: x fastest, then z, then y.
pub fn positions(min: BlockPos, max: BlockPos) -> impl Iterator<Item = BlockPos> {
    (min.y..=max.y).flat_map(move |y| {
        (min.z..=max.z).flat_map(move |z| (min.x..=max.x).map(move |x| BlockPos { x, y, z }))
    })
}

/// The direction someone with this yaw and pitch (in degrees) looks in.
#[must_use]
pub fn direction(yaw: f32, pitch: f32) -> Vec3 {
    let (yaw, pitch) = (f64::from(yaw).to_radians(), f64::from(pitch).to_radians());
    Vec3 { x: -yaw.sin() * pitch.cos(), y: -pitch.sin(), z: yaw.cos() * pitch.cos() }
}

/// The UUID, or `None` for the nil UUID the server uses for "nobody".
#[must_use]
pub fn some(uuid: Uuid) -> Option<Uuid> {
    (!uuid.is_nil()).then_some(uuid)
}

/// A UUID in its usual form with dashes.
#[must_use]
pub fn uuid_text(uuid: Uuid) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        uuid.hi >> 32,
        (uuid.hi >> 16) & 0xffff,
        uuid.hi & 0xffff,
        uuid.lo >> 48,
        uuid.lo & 0xffff_ffff_ffff
    )
}

/// Reads [`uuid_text`] back (dashes optional).
#[must_use]
pub fn parse_uuid(text: &str) -> Option<Uuid> {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    Some(Uuid {
        hi: u64::from_str_radix(&hex[..16], 16).ok()?,
        lo: u64::from_str_radix(&hex[16..], 16).ok()?,
    })
}

/// A number for players: at most two decimals, none for whole numbers.
#[must_use]
pub fn nice(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    // Adding zero turns -0 into 0.
    format!("{}", rounded + 0.0)
}

/// A roman numeral (levels 1 to 3999), the plain number outside.
#[must_use]
pub fn roman(value: i64) -> String {
    const PARTS: [(i64, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    if !(1..4000).contains(&value) {
        return value.to_string();
    }
    let mut left = value;
    let mut out = String::new();
    for (n, text) in PARTS {
        while left >= n {
            out.push_str(text);
            left -= n;
        }
    }
    out
}

/// A resource location with the `minecraft` namespace when it has none, in lower case.
#[must_use]
pub fn namespaced(name: &str) -> String {
    let name = name.trim().to_ascii_lowercase();
    if name.contains(':') { name } else { format!("minecraft:{name}") }
}

/// Tells about something that failed while the server runs: at most one line every ten seconds, so
/// that a mistake in a busy effect cannot flood the console. Entities that are gone by now are
/// normal.
pub fn failed(what: impl std::fmt::Display, e: &soulshale_plugin::Error) {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    if e.code() == soulshale_plugin::ErrorCode::NotFound {
        soulshale_plugin::debug!("{what}: {e}");
        return;
    }
    let now = std::time::Instant::now();
    {
        let mut last = lock(&LAST);
        if last.is_some_and(|at| now.duration_since(at).as_secs() < 10) {
            return;
        }
        *last = Some(now);
    }
    soulshale_plugin::warn!("{what}: {e}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chances_and_rounding() {
        assert!(roll(100.0) && !roll(0.0) && !roll(-5.0) && !roll(f64::NAN));
        let hits = (0..20_000).filter(|_| roll(25.0)).count();
        assert!((4_500..5_500).contains(&hits), "{hits}");
        assert_eq!(round_random(3.0), 3);
        let sum: i64 = (0..20_000).map(|_| round_random(1.5)).sum();
        assert!((29_000..31_000).contains(&sum), "{sum}");
        assert!((0..1000).all(|_| random_index(3) < 3));
    }

    #[test]
    fn texts() {
        assert_eq!(roman(4), "IV");
        assert_eq!(roman(1994), "MCMXCIV");
        assert_eq!(roman(0), "0");
        assert_eq!(nice(2.0), "2");
        assert_eq!(nice(2.345), "2.35");
        assert_eq!(nice(-0.001), "0");
        assert_eq!(namespaced("Stone"), "minecraft:stone");
        assert_eq!(namespaced("a:b"), "a:b");
        let id = Uuid { hi: 0x1234_5678_9abc_def0, lo: 0x0fed_cba9_8765_4321 };
        assert_eq!(parse_uuid(&uuid_text(id)).map(super::id), Some(super::id(id)));
        assert!(parse_uuid("nope").is_none());
    }
}
