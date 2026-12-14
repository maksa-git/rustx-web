//! Geometry for the details and icon views. Scroll offsets are item indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Details,
    Medium,
    Large,
}

pub struct DetailsColumns {
    pub name: i32,
    pub kind: i32,
    pub size: i32,
    pub modified: i32,
    pub end: i32,
    pub compact: bool,
    pub trash: bool,
}

impl DetailsColumns {
    pub fn new(left: i32, right: i32, trash: bool) -> Self {
        let width = right - left;
        let compact = width < if trash { 436 } else { 240 };
        let (kind, size, modified) = if compact {
            (right - 104.min(width / 2), right, right)
        } else if trash {
            (
                right - 360.min(((width - 6) / 2).max(240)),
                right - 196,
                right - 132,
            )
        } else {
            let modified = right - (width / 5).clamp(62, 78);
            let size = modified - (width / 6).clamp(47, 72);
            let kind = size - (width / 5).clamp(67, 90);
            (kind, size, modified)
        };
        Self {
            name: left + 16,
            kind,
            size,
            modified,
            end: right - 10,
            compact,
            trash,
        }
    }

    pub fn sort_column(&self, x: i32) -> usize {
        if x < self.kind {
            0
        } else if self.compact || x < self.size {
            1
        } else if x < self.modified {
            2
        } else {
            3
        }
    }
}

impl ViewMode {
    pub fn cell(self) -> Option<(i32, i32)> {
        match self {
            Self::Details => None,
            Self::Medium => Some((118, 118)),
            Self::Large => Some((164, 164)),
        }
    }

    pub fn columns(self, width: i32) -> usize {
        self.cell().map_or(1, |(w, _)| (width / w).max(1) as usize)
    }

    pub fn visible(self, width: i32, height: i32) -> usize {
        let row_height = self.cell().map_or(30, |(_, h)| h);
        self.columns(width) * (height / row_height).max(1) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_geometry_handles_narrow_windows() {
        assert_eq!(ViewMode::Details.visible(600, 90), 3);
        assert_eq!(ViewMode::Medium.columns(50), 1);
        assert_eq!(ViewMode::Medium.visible(360, 240), 6);
        assert_eq!(ViewMode::Large.visible(360, 328), 4);
    }

    #[test]
    fn details_geometry_keeps_left_padding_and_sort_targets() {
        let split = DetailsColumns::new(220, 560, false);
        assert_eq!(split.name, 236);
        assert!(!split.compact);
        assert_eq!(
            [split.name, split.kind, split.size, split.modified].map(|x| split.sort_column(x)),
            [0, 1, 2, 3]
        );
        let with_preview = DetailsColumns::new(220, 470, false);
        assert!(!with_preview.compact);
        assert!(with_preview.kind - with_preview.name > 50);
        let narrow = DetailsColumns::new(220, 452, false);
        assert!(narrow.compact);
        assert_eq!(narrow.sort_column(narrow.kind), 1);
    }
}
