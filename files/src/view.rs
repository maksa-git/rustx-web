//! Geometry for the details and icon views. Scroll offsets are item indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Details,
    Medium,
    Large,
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
}
