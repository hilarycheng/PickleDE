//! Keep distant changes separate without allocating per frame or growing an unbounded region list.
use smithay::utils::{Physical, Rectangle};

type Area = Rectangle<i32, Physical>;

#[derive(Default)]
pub(crate) struct Damage {
    areas: [Area; 8],
    len: usize,
}

impl Damage {
    pub fn full(size: (i32, i32)) -> Self {
        let mut damage = Self::default();
        damage.add(Area::from_size(size.into()));
        damage
    }

    pub fn as_slice(&self) -> &[Area] {
        &self.areas[..self.len]
    }

    pub fn as_mut_slice(&mut self) -> &mut [Area] {
        &mut self.areas[..self.len]
    }

    pub fn bounds(&self) -> Option<Area> {
        self.as_slice().iter().copied().reduce(|a, b| a.merge(b))
    }

    pub fn add(&mut self, mut region: Area) {
        if region.is_empty() {
            return;
        }
        // Never blend a translucent pixel twice. An enlarged rectangle can reach earlier ones.
        let mut index = 0;
        while index < self.len {
            // Joining perpendicular border strips would repaint the entire window.
            let old = self.areas[index];
            if old.overlaps(region)
                || (old.overlaps_or_touches(region)
                    && ((old.loc.x == region.loc.x && old.size.w == region.size.w)
                        || (old.loc.y == region.loc.y && old.size.h == region.size.h)))
            {
                region = region.merge(self.areas[index]);
                self.len -= 1;
                self.areas[index] = self.areas[self.len];
                index = 0;
            } else {
                index += 1;
            }
        }
        if self.len == self.areas.len() {
            region = region.merge(self.bounds().unwrap());
            self.len = 0;
        }
        self.areas[self.len] = region;
        self.len += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disjoint_updates_stay_separate_until_a_merge_bridges_them() {
        let mut damage = Damage::default();
        let area = |x, y, w, h| Area::new((x, y).into(), (w, h).into());
        damage.add(area(0, 0, 0, 2));
        assert!(damage.as_slice().is_empty());
        damage.add(area(8, 8, 2, 2));
        damage.add(area(0, 0, 10, 2));
        damage.add(area(0, 0, 10, 2));
        assert_eq!(damage.as_slice().len(), 2);
        damage.add(area(0, 1, 2, 9));
        assert_eq!(damage.as_slice(), [area(0, 0, 10, 10)]);
    }

    #[test]
    fn focus_borders_leave_both_window_interiors_untouched() {
        let mut damage = Damage::default();
        for x in [0, 650] {
            for (left, top, w, h) in [
                (x, 0, 640, 2),
                (x, 718, 640, 2),
                (x, 2, 2, 716),
                (x + 638, 2, 2, 716),
            ] {
                damage.add(Area::new((left, top).into(), (w, h).into()));
            }
        }
        assert_eq!(damage.as_slice().len(), 8);
        assert_eq!(
            damage
                .as_slice()
                .iter()
                .map(|r| r.size.w * r.size.h)
                .sum::<i32>(),
            2 * (640 * 720 - 636 * 716)
        );
    }

    #[test]
    fn fragmented_damage_stays_bounded_and_covers_every_input_pixel() {
        let mut damage = Damage::default();
        for i in 0..100 {
            damage.add(Area::new((i * 3, i * 2).into(), (1, 1).into()));
            assert!(damage.as_slice().len() <= 8);
            for p in 0..=i {
                assert!(damage.as_slice().iter().any(|r| r.contains((p * 3, p * 2))));
            }
        }
    }
}
