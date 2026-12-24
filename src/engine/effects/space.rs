//! Whether a player's body can be moved somewhere. The server only answers rays, so the body is
//! probed with a grid of them, close enough for panes, bars and trapdoors.

use soulshale_plugin::prelude::*;

/// Half the width and the height of a standing player.
const HALF: f64 = 0.3;
const HEIGHT: f64 = 1.8;
/// Keeps a probe off the surfaces a body only touches.
const SKIN: f64 = 0.001;

/// Whether something solid lies between two points, one of them inside it included.
pub(super) trait Ray: FnMut(Vec3, Vec3) -> Result<bool> {}
impl<T: FnMut(Vec3, Vec3) -> Result<bool>> Ray for T {}

fn moved(at: Vec3, x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x: at.x + x, y: at.y + y, z: at.z + z }
}

/// Places across the body, edges included.
fn across(parts: u32) -> impl Iterator<Item = f64> {
    (0..=parts).map(move |i| (HALF - SKIN) * (2.0 * f64::from(i) / f64::from(parts) - 1.0))
}

/// Whether nothing solid is where a body with its feet at `feet` would be.
pub(super) fn fits(ray: &mut impl Ray, feet: Vec3) -> Result<bool> {
    for x in across(5) {
        for z in across(5) {
            let (low, high) = (moved(feet, x, SKIN, z), moved(feet, x, HEIGHT - SKIN, z));
            if ray(low, high)? || ray(high, low)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether a body can be moved in a straight line without meeting anything solid.
fn way_is_clear(ray: &mut impl Ray, from: Vec3, to: Vec3) -> Result<bool> {
    for x in across(2) {
        for z in across(2) {
            // From just above a carpet up to the head.
            for i in 0..=10 {
                let y = 0.1 + 0.167 * f64::from(i);
                if ray(moved(from, x, y, z), moved(to, x, y, z))? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// The farthest place towards `look`, up to `reach`, that a body at `from` can be moved to. Where
/// that would put the feet into a floor, the place above it is taken.
pub(super) fn destination(ray: &mut impl Ray, from: Vec3, look: Vec3, reach: f64) -> Result<Option<Vec3>> {
    // Bounded for the longest distance.
    let step = (reach / 24.0).max(0.5);
    let mut distance = reach;
    while distance >= 1.0 {
        let straight = moved(from, look.x * distance, look.y * distance, look.z * distance);
        for lift in 0..=6 {
            let to = moved(straight, 0.0, 0.25 * f64::from(lift), 0.0);
            let far = (to.x - from.x).hypot(to.y - from.y).hypot(to.z - from.z) >= 1.0;
            if far && fits(ray, to)? && way_is_clear(ray, from, to)? {
                return Ok(Some(to));
            }
        }
        distance -= step;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Solid = ([f64; 3], [f64; 3]);

    /// A ray against boxes: the slab test.
    fn hits(boxes: &[Solid], from: Vec3, to: Vec3) -> bool {
        let start = [from.x, from.y, from.z];
        let way = [to.x - from.x, to.y - from.y, to.z - from.z];
        boxes.iter().any(|(min, max)| {
            let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
            for axis in 0..3 {
                let (a, b) = (min[axis] - start[axis], max[axis] - start[axis]);
                if way[axis] == 0.0 {
                    if a >= 0.0 || b <= 0.0 {
                        return false;
                    }
                } else {
                    let (near, far) = (a / way[axis], b / way[axis]);
                    enter = enter.max(near.min(far));
                    leave = leave.min(near.max(far));
                }
            }
            enter < leave
        })
    }

    fn go(boxes: &[Solid], look: [f64; 3], reach: f64) -> Option<Vec3> {
        let mut ray = |a, b| Ok(hits(boxes, a, b));
        let from = Vec3 { x: 0.5, y: 0.0, z: 0.5 };
        destination(&mut ray, from, Vec3 { x: look[0], y: look[1], z: look[2] }, reach).ok().flatten()
    }

    /// A trapdoor-thin floor under the player.
    const FLOOR: Solid = ([-20.0, -0.1875, -20.0], [20.0, 0.0, 20.0]);
    const DOWN: f64 = std::f64::consts::FRAC_1_SQRT_2;

    #[test]
    fn a_thin_floor_holds_in_every_direction() {
        for (x, z) in [(DOWN, 0.0), (-DOWN, 0.0), (0.0, DOWN), (0.0, -DOWN)] {
            let to = go(&[FLOOR], [x, -DOWN, z], 1.5);
            assert!(to.is_some_and(|to| to.y >= 0.0 && to.y < 0.5), "{to:?}");
        }
        // Straight down leads nowhere but through it.
        assert!(go(&[FLOOR], [0.0, -1.0, 0.0], 5.0).is_none());
    }

    #[test]
    fn a_thin_ceiling_and_a_pane_are_not_passed() {
        let ceiling: Solid = ([-20.0, 3.0, -20.0], [20.0, 3.1875, 20.0]);
        let to = go(&[FLOOR, ceiling], [DOWN, DOWN, 0.0], 8.0);
        assert!(to.is_some_and(|to| to.y >= 0.0 && to.y + HEIGHT <= 3.0), "{to:?}");
        let pane: Solid = ([3.4375, 0.0, -20.0], [3.5625, 3.0, 20.0]);
        let to = go(&[FLOOR, pane], [1.0, 0.0, 0.0], 8.0);
        assert!(to.is_some_and(|to| to.x + HALF <= 3.4375), "{to:?}");
    }

    #[test]
    fn a_body_needs_room() {
        // A gap of one block ahead: the eyes see through, the body does not go.
        let wall: Solid = ([2.0, 1.0, -20.0], [20.0, 5.0, 20.0]);
        let to = go(&[FLOOR, wall], [1.0, 0.0, 0.0], 8.0);
        assert!(to.is_some_and(|to| to.x + HALF <= 2.0), "{to:?}");
        let mut ray = |a, b| Ok(hits(&[FLOOR, wall], a, b));
        assert!(!fits(&mut ray, Vec3 { x: 4.0, y: 0.0, z: 0.5 }).unwrap_or(true));
        assert!(fits(&mut ray, Vec3 { x: 0.5, y: 0.0, z: 0.5 }).unwrap_or(false));
    }
}
