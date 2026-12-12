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
            if self.areas[index].overlaps_or_touches(region) {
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
