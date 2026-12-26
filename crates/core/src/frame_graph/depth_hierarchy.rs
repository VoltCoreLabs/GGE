//! Bounded half-first layout for the shared metric depth hierarchy. No native
//! resource creation, camera discovery, quality or physical-memory prediction.
use super::{Domain, Format, Shape};

pub const MAX_DEPTH_AXIS: u32 = 4096;
pub const MAX_DEPTH_LEVELS: u8 = 12;

/// One explicitly requested nonempty prefix of the ceil-half ladder. Level 1
/// covers 2x2 source pixels, including partial tiles at odd image edges. A
/// 1x1 source has one (1x1) seed; never repeated 1x1 reductions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DepthHierarchyLayout {
    source: [u32; 2],
    levels: u8,
}
impl DepthHierarchyLayout {
    pub fn new(source: [u32; 2], levels: u8) -> Option<Self> {
        if source
            .into_iter()
            .any(|v| !(1..=MAX_DEPTH_AXIS).contains(&v))
            || !(1..=MAX_DEPTH_LEVELS).contains(&levels)
        {
            return None;
        }
        let mut extent = source;
        for level in 1..=levels {
            extent = extent.map(|v| v.div_ceil(2));
            if extent == [1, 1] && level != levels {
                return None;
            }
        }
        Some(Self { source, levels })
    }
    pub const fn source(self) -> [u32; 2] {
        self.source
    }
    pub const fn levels(self) -> u8 {
        self.levels
    }
    pub fn shape(self, level: u8) -> Option<Shape> {
        if !(1..=self.levels).contains(&level) {
            return None;
        }
        let span = 1u32 << level;
        Some(Shape {
            width: self.source[0].div_ceil(span),
            height: self.source[1].div_ceil(span),
            samples: 1,
            format: Format::Rgba32Float,
            domain: Domain::MetricDepthRange,
        })
    }
    /// Sum of actual descriptor payload bytes of the requested F4 textures.
    /// Excludes the original depth, CBs, allocator alignment and driver memory.
    pub fn logical_bytes(self) -> u64 {
        (1..=self.levels)
            .map(|level| {
                let s = self.shape(level).expect("validated level");
                u64::from(s.width) * u64::from(s.height) * 16
            })
            .sum()
    }
}

/// Explicit conventional forward perspective depth convention, metric Z. This
/// is a validated numerical control, not proof of any actual D32 producer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthProjection {
    near: f32,
    far: f32,
}
impl DepthProjection {
    pub fn new(near: f32, far: f32) -> Option<Self> {
        ((0.05..=10.).contains(&near)
            && far.is_finite()
            && far > near + 0.01
            && far <= 1024.
            && far <= near * 4096.)
            .then_some(Self { near, far })
    }
    pub const fn near(self) -> f32 {
        self.near
    }
    pub const fn far(self) -> f32 {
        self.far
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_odd_edges_bounds_and_metric_projection() {
        for (extent, n, expected, bytes) in [
            ([7, 5], 3, &[[4, 3], [2, 2], [1, 1]][..], 272),
            ([1, 1], 1, &[[1, 1]][..], 16),
            ([1, 9], 2, &[[1, 5], [1, 3]][..], 128),
        ] {
            let layout = DepthHierarchyLayout::new(extent, n).unwrap();
            assert_eq!(layout.logical_bytes(), bytes);
            for (i, &shape) in expected.iter().enumerate() {
                let level = layout.shape(i as u8 + 1).unwrap();
                assert_eq!([level.width, level.height], shape);
            }
            assert!(layout.shape(0).is_none() && layout.shape(n + 1).is_none());
        }
        assert_eq!(
            DepthHierarchyLayout::new([4096, 4096], 12)
                .unwrap()
                .shape(12)
                .unwrap()
                .width,
            1
        );
        assert!(DepthHierarchyLayout::new([4096, 4096], 13).is_none());
        assert!(DepthHierarchyLayout::new([4097, 1], 1).is_none());
        assert!(DepthHierarchyLayout::new([0, 3], 1).is_none());
        assert!(DepthHierarchyLayout::new([7, 5], 0).is_none());
        assert!(DepthHierarchyLayout::new([1, 1], 2).is_none());
        // A shared level is never an external import/history or scene export.
        use super::super::{PlanError, Resource, ResourceId, Storage, Variant, compile};
        let level = DepthHierarchyLayout::new([7, 5], 1)
            .unwrap()
            .shape(1)
            .unwrap();
        let id = ResourceId(5);
        let variant = Variant::new(0).unwrap();
        for storage in [
            Storage::Input { backing: 1 },
            Storage::PreviousHistory { backing: 1 },
            Storage::ExternalOutput { backing: 1 },
            Storage::NextHistory,
        ] {
            assert_eq!(
                compile(
                    &[Resource {
                        id,
                        shape: level,
                        storage
                    }],
                    &[],
                    &[],
                    variant
                ),
                Err(PlanError::InternalOnly(id))
            );
        }
        assert_eq!(
            compile(
                &[Resource {
                    id,
                    shape: level,
                    storage: Storage::Retained
                }],
                &[],
                &[id],
                variant
            ),
            Err(PlanError::InternalOnly(id))
        );
        assert!(DepthProjection::new(0.1, 100.).is_some());
        for (near, far) in [
            (0., 1.),
            (1., 1.),
            (0.05, 1024.),
            (f32::NAN, 1.),
            (1., f32::INFINITY),
        ] {
            assert!(DepthProjection::new(near, far).is_none());
        }
    }
}
