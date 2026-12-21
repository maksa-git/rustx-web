use super::{SnapZone, MIN_WIN_H, MIN_WIN_W};

pub(super) type Rect = (i32, i32, i32, i32);

#[derive(Clone, Copy)]
pub(super) struct WorkArea {
    pub width: i32,
    pub top: i32,
    pub height: i32,
}

impl WorkArea {
    pub fn new(width: i32, height: i32, bar: i32, dock: i32) -> Self {
        let top = bar.min((height - 1).max(0));
        Self {
            width: width.max(1),
            top,
            height: (height - top - dock).max(1),
        }
    }

    pub fn fit(self, (x, y, w, h): Rect) -> Rect {
        let w = w.max(MIN_WIN_W).min(self.width);
        let h = h.max(MIN_WIN_H).min(self.height);
        (
            x.clamp(0, self.width - w),
            y.clamp(self.top, self.top + self.height - h),
            w,
            h,
        )
    }

    pub fn snap(self, zone: SnapZone) -> Option<Rect> {
        let (w, h, y) = (self.width, self.height, self.top);
        let (left, upper) = ((w / 2).max(1), (h / 2).max(1));
        let (right, lower) = ((w - left).max(1), (h - upper).max(1));
        match zone {
            SnapZone::Left => Some((0, y, left, h)),
            SnapZone::Right => Some((w - right, y, right, h)),
            SnapZone::Maximize => Some((0, y, w, h)),
            SnapZone::TopLeft => Some((0, y, left, upper)),
            SnapZone::TopRight => Some((w - right, y, right, upper)),
            SnapZone::BottomLeft => Some((0, y + h - lower, left, lower)),
            SnapZone::BottomRight => Some((w - right, y + h - lower, right, lower)),
            SnapZone::None => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_dimensions_tile_without_gaps_or_overlap() {
        let area = WorkArea::new(801, 601, 40, 80);
        assert_eq!(area.snap(SnapZone::TopLeft), Some((0, 40, 400, 240)));
        assert_eq!(area.snap(SnapZone::BottomRight), Some((400, 280, 401, 241)));
        assert_eq!(area.snap(SnapZone::Maximize), Some((0, 40, 801, 481)));
    }

    #[test]
    fn restored_geometry_fits_after_display_shrinks() {
        let area = WorkArea::new(640, 480, 40, 80);
        assert_eq!(area.fit((1000, 800, 900, 200)), (0, 200, 640, 200));
        assert_eq!(
            WorkArea::new(180, 200, 40, 80).fit((1, 1, 1, 1)),
            (0, 40, 180, 80)
        );
    }
}
