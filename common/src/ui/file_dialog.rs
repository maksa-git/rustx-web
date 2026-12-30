use super::{
    draw_btn, draw_danger_btn, draw_input, draw_outlined_btn, draw_primary_btn, draw_vscrollbar,
};
use crate::app::{fmt_bytes, KEY_BACKSPACE, KEY_ESCAPE, KEY_KP_ENTER, KEY_RETURN};
use crate::gfx::{FontCache, ScaledCanvas};
use crate::theme::{self as th, AccentPalette};
use std::fs;
use std::path::{Path, PathBuf};

const SB_W: i32 = 148;
const HDR_H: i32 = 44;
const PATH_H: i32 = 38;
const FOOT_H: i32 = 52;
const ROW_H: i32 = 28;
const PLACE_H: i32 = 30;
const DIALOG_R: i32 = th::adwaita::RADIUS_LG; // 15px
const VIEW_R: i32 = th::adwaita::RADIUS_MD; // 12px
const ITEM_R: i32 = th::adwaita::RADIUS_SM; // 9px

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FileDialogMode {
    OpenFile,
    SaveFile,
    PickDir,
}

#[derive(Clone)]
pub struct DialogEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

pub enum FileDialogOutcome {
    None,
    Cancelled,
    Confirmed(PathBuf),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DialogHover {
    None,
    Place(usize),
    UpBtn,
    Row(usize),
    Input,
    Confirm,
    Cancel,
}

pub struct FileDialog {
    pub mode: FileDialogMode,
    pub title: String,
    pub dir: PathBuf,
    pub filename: String,
    pub ext_filter: Vec<String>,
    pub entries: Vec<DialogEntry>,
    pub places: Vec<(String, PathBuf)>,
    pub selected: Option<usize>,
    pub scroll: usize,
    pub input_focused: bool,
    pub hover: DialogHover,
    pub last_click: Option<(usize, std::time::Instant)>,
    pending_replace: Option<PathBuf>,
}

impl FileDialog {
    pub fn open(
        mode: FileDialogMode,
        title: &str,
        start_dir: &Path,
        default_name: &str,
        ext_filter: &[&str],
    ) -> Self {
        let home = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/tmp"));
        let candidates = [
            ("Home", home.clone()),
            ("Desktop", home.join("Desktop")),
            ("Documents", home.join("Documents")),
            ("Downloads", home.join("Downloads")),
            ("Pictures", home.join("Pictures")),
            ("Music", home.join("Music")),
            ("Videos", home.join("Videos")),
            ("Root /", PathBuf::from("/")),
        ];
        let places: Vec<(String, PathBuf)> = candidates
            .into_iter()
            .filter(|(_, p)| p.is_dir())
            .map(|(s, p)| (s.to_string(), p))
            .collect();

        let dir = if start_dir.is_dir() {
            std::path::absolute(start_dir).unwrap_or_else(|_| start_dir.to_path_buf())
        } else {
            home
        };
        let mut dlg = Self {
            mode,
            title: title.to_string(),
            dir,
            filename: default_name.to_string(),
            ext_filter: ext_filter.iter().map(|s| s.to_ascii_lowercase()).collect(),
            entries: Vec::new(),
            places,
            selected: None,
            scroll: 0,
            input_focused: mode == FileDialogMode::SaveFile,
            hover: DialogHover::None,
            last_click: None,
            pending_replace: None,
        };
        dlg.reload();
        dlg
    }

    pub fn reload(&mut self) {
        self.entries = list_dialog_entries(
            &self.dir,
            &self.ext_filter,
            self.mode == FileDialogMode::PickDir,
        );
        self.selected = None;
        self.scroll = 0;
        self.last_click = None;
        self.pending_replace = None;
        self.hover = DialogHover::None;
    }

    fn box_rect(win_w: i32, win_h: i32) -> (i32, i32, i32, i32) {
        let bw = (win_w - 64).clamp(440, 680);
        let bh = (win_h - 60).clamp(340, 480);
        ((win_w - bw) / 2, (win_h - bh) / 2, bw, bh)
    }

    fn visible_rows(bh: i32) -> usize {
        ((bh - HDR_H - PATH_H - FOOT_H - 18) / ROW_H).max(4) as usize
    }

    pub fn hit_test(&self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> DialogHover {
        let (bx, by, bw, bh) = Self::box_rect(win_w, win_h);
        if lx < bx || lx >= bx + bw || ly < by || ly >= by + bh {
            return DialogHover::None;
        }
        let places_y = by + HDR_H + 6;
        if lx >= bx + 8 && lx < bx + SB_W - 8 && ly >= places_y {
            let idx = ((ly - places_y) / PLACE_H) as usize;
            if idx < self.places.len() {
                return DialogHover::Place(idx);
            }
        }
        let up_x = bx + SB_W + 12;
        let up_y = by + HDR_H + 6;
        if lx >= up_x && lx <= up_x + 48 && ly >= up_y && ly <= up_y + 28 {
            return DialogHover::UpBtn;
        }
        let list_x = bx + SB_W + 12;
        let list_y = by + HDR_H + PATH_H + 6;
        let list_w = bw - SB_W - 24;
        let vis = Self::visible_rows(bh);
        let list_h = (vis as i32) * ROW_H;
        if lx >= list_x && lx <= list_x + list_w && ly >= list_y && ly < list_y + list_h {
            let row = ((ly - list_y) / ROW_H) as usize;
            if self.scroll + row < self.entries.len() {
                return DialogHover::Row(self.scroll + row);
            }
        }
        let foot_y = by + bh - FOOT_H;
        if self.mode == FileDialogMode::SaveFile {
            let in_x = bx + SB_W + 12;
            let in_w = bw - SB_W - 200;
            if lx >= in_x && lx <= in_x + in_w && ly >= foot_y + 11 && ly <= foot_y + 41 {
                return DialogHover::Input;
            }
        }
        let ok_x = bx + bw - 94;
        let can_x = ok_x - 86;
        if ly >= foot_y + 11 && ly <= foot_y + 41 {
            if lx >= ok_x && lx <= ok_x + 82 {
                return DialogHover::Confirm;
            }
            if lx >= can_x && lx <= can_x + 78 {
                return DialogHover::Cancel;
            }
        }
        DialogHover::None
    }

    pub fn handle_motion(&mut self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> bool {
        let h = self.hit_test(lx, ly, win_w, win_h);
        if h != self.hover {
            self.hover = h;
            true
        } else {
            false
        }
    }

    pub fn handle_wheel(&mut self, delta: i32, win_h: i32) -> bool {
        let (_, _, _, bh) = Self::box_rect(680, win_h);
        let vis = Self::visible_rows(bh);
        let max_s = self.entries.len().saturating_sub(vis);
        let next = if delta == 0 {
            return false;
        } else if delta < 0 {
            self.scroll.saturating_sub(2)
        } else {
            (self.scroll + 2).min(max_s)
        };
        if next != self.scroll {
            self.scroll = next;
            self.hover = DialogHover::None;
            self.last_click = None;
            true
        } else {
            false
        }
    }

    pub fn handle_click(&mut self, lx: i32, ly: i32, win_w: i32, win_h: i32) -> FileDialogOutcome {
        let hit = self.hit_test(lx, ly, win_w, win_h);
        self.input_focused = hit == DialogHover::Input;
        if hit != DialogHover::Confirm {
            self.pending_replace = None;
        }
        if !matches!(hit, DialogHover::Row(_)) {
            self.last_click = None;
        }
        if self.input_focused {
            self.selected = None;
        }
        match hit {
            DialogHover::Place(idx) => {
                if let Some((_, p)) = self.places.get(idx) {
                    self.dir = p.clone();
                    self.reload();
                }
            }
            DialogHover::UpBtn => {
                if let Some(parent) = self.dir.parent() {
                    self.dir = parent.to_path_buf();
                    self.reload();
                }
            }
            DialogHover::Row(idx) => {
                let now = std::time::Instant::now();
                let dbl = self
                    .last_click
                    .map(|(prev, t)| prev == idx && now.duration_since(t).as_millis() < 420)
                    .unwrap_or(false);
                self.last_click = Some((idx, now));
                if let Some(entry) = self.entries.get(idx).cloned() {
                    if entry.is_dir {
                        if dbl {
                            self.dir = entry.path;
                            self.reload();
                        } else {
                            self.selected = Some(idx);
                            if self.mode == FileDialogMode::PickDir {
                                self.filename = entry.name;
                            }
                        }
                    } else {
                        self.selected = Some(idx);
                        self.filename = entry.name.clone();
                        if dbl && self.mode == FileDialogMode::OpenFile && entry.path.is_file() {
                            return FileDialogOutcome::Confirmed(entry.path);
                        }
                    }
                }
            }
            DialogHover::Cancel => return FileDialogOutcome::Cancelled,
            DialogHover::Confirm => return self.try_confirm(),
            DialogHover::Input | DialogHover::None => {}
        }
        FileDialogOutcome::None
    }

    fn try_confirm(&mut self) -> FileDialogOutcome {
        match self.mode {
            FileDialogMode::PickDir => {
                if let Some(idx) = self.selected {
                    if let Some(e) = self.entries.get(idx) {
                        if e.is_dir && e.path.is_dir() {
                            return FileDialogOutcome::Confirmed(e.path.clone());
                        }
                    }
                    return FileDialogOutcome::None;
                }
                if self.dir.is_dir() {
                    FileDialogOutcome::Confirmed(self.dir.clone())
                } else {
                    FileDialogOutcome::None
                }
            }
            FileDialogMode::OpenFile => {
                if let Some(idx) = self.selected {
                    if let Some(e) = self.entries.get(idx).cloned() {
                        if e.is_dir {
                            self.dir = e.path;
                            self.reload();
                            return FileDialogOutcome::None;
                        }
                        if e.path.is_file() {
                            return FileDialogOutcome::Confirmed(e.path);
                        }
                    }
                }
                FileDialogOutcome::None
            }
            FileDialogMode::SaveFile => {
                if let Some(entry) = self.selected.and_then(|i| self.entries.get(i)) {
                    if entry.is_dir {
                        self.dir = entry.path.clone();
                        self.reload();
                        return FileDialogOutcome::None;
                    }
                }
                let name = &self.filename;
                if name.trim().is_empty()
                    || matches!(name.as_str(), "." | "..")
                    || name.contains(['/', '\0'])
                {
                    return FileDialogOutcome::None;
                }
                let path = self.dir.join(name);
                if path.is_dir() {
                    self.dir = path;
                    self.filename.clear();
                    self.reload();
                    FileDialogOutcome::None
                } else {
                    match fs::symlink_metadata(&path) {
                        Ok(meta) if !meta.is_file() => FileDialogOutcome::None,
                        Ok(_) if self.pending_replace.as_ref() != Some(&path) => {
                            self.pending_replace = Some(path);
                            FileDialogOutcome::None
                        }
                        Ok(_) => FileDialogOutcome::Confirmed(path),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                            FileDialogOutcome::Confirmed(path)
                        }
                        Err(_) => FileDialogOutcome::None,
                    }
                }
            }
        }
    }

    pub fn handle_key(&mut self, sym: u32, ch: Option<char>) -> FileDialogOutcome {
        if sym == KEY_ESCAPE {
            return FileDialogOutcome::Cancelled;
        }
        if sym == KEY_RETURN || sym == KEY_KP_ENTER {
            return self.try_confirm();
        }
        if self.mode == FileDialogMode::SaveFile && self.input_focused {
            self.pending_replace = None;
            if sym == KEY_BACKSPACE {
                self.filename.pop();
            } else if let Some(c) = ch {
                if !c.is_control() && c != '/' {
                    self.filename.push(c);
                }
            }
        }
        FileDialogOutcome::None
    }

    pub fn draw(
        &self,
        sc: &mut ScaledCanvas,
        fonts: &mut FontCache,
        win_w: i32,
        win_h: i32,
        accent: AccentPalette,
    ) {
        let scrim_alpha = if accent.is_light() { 82 } else { 115 };
        sc.fill_rect(0, 0, win_w, win_h, 0x000006, scrim_alpha);

        let (bx, by, bw, bh) = Self::box_rect(win_w, win_h);
        let dlg_bg = accent.bg_base;

        // Soft drop shadow + 15px outer dialog frame.
        sc.fill_rounded_rect(bx, by + 5, bw, bh, DIALOG_R, 0x000000, 88);
        sc.fill_rounded_rect(bx, by, bw, bh, DIALOG_R, dlg_bg, 255);

        // Full-height Nautilus split left places sidebar + crisp 1px dark vertical separator.
        sc.fill_rounded_rect_corners(
            bx,
            by,
            SB_W,
            bh,
            DIALOG_R,
            0,
            0,
            DIALOG_R,
            accent.bg_sidebar,
            255,
        );
        let split_col = if accent.is_light() { 0x000006 } else { 0x000000 };
        let split_alpha = if accent.is_light() { 26 } else { 115 };
        sc.fill_rect(bx + SB_W - 1, by, 1, bh, split_col, split_alpha);
        sc.draw_text_bold(fonts, "Places", bx + 16, by + 28, 12.5, accent.text_primary);

        let places_y = by + HDR_H + 6;
        for (i, (label, path)) in self.places.iter().enumerate() {
            let py = places_y + (i as i32) * PLACE_H;
            let act = self.dir == *path;
            let hov = self.hover == DialogHover::Place(i);
            let tint = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
            if act {
                sc.fill_rounded_rect(
                    bx + 8,
                    py,
                    SB_W - 16,
                    PLACE_H - 2,
                    ITEM_R,
                    tint,
                    if accent.is_light() { 23 } else { 28 },
                );
            } else if hov {
                sc.fill_rounded_rect(
                    bx + 8,
                    py,
                    SB_W - 16,
                    PLACE_H - 2,
                    ITEM_R,
                    tint,
                    if accent.is_light() { 13 } else { 15 },
                );
            }
            let fg = if act && !accent.is_light() {
                0xFFFFFF
            } else {
                accent.text_primary
            };
            #[cfg(feature = "icons")]
            let text_x = {
                use crate::icons::{draw_symbol, Symbol};
                let sym = match label.as_str() {
                    "Home" => Symbol::Home,
                    "Downloads" => Symbol::Download,
                    "Pictures" => Symbol::Photo,
                    "Music" => Symbol::Music,
                    "Videos" => Symbol::Play,
                    _ => Symbol::Folder,
                };
                draw_symbol(sc, sym, bx + 22, py + (PLACE_H - 2) / 2, 13, fg);
                bx + 36
            };
            #[cfg(not(feature = "icons"))]
            let text_x = bx + 18;
            sc.draw_text_w(fonts, label, text_x, py + 18, 11.5, fg, act);
        }

        // Seamless right pane header title (no horizontal divider when unscrolled).
        let title = if self.pending_replace.is_some() {
            "Replace existing file?"
        } else {
            &self.title
        };
        sc.draw_text_bold(fonts, title, bx + SB_W + 14, by + 28, 14.0, accent.text_primary);

        // Flat Up button + Nautilus-style `#36363a` 9px pill pathbar.
        let up_x = bx + SB_W + 12;
        let up_y = by + HDR_H + 6;
        draw_btn(
            sc,
            fonts,
            up_x,
            up_y,
            48,
            28,
            "Up",
            self.hover == DialogHover::UpBtn,
            false,
            accent,
        );
        let dir_str = self.dir.to_string_lossy();
        let path_w = bw - SB_W - 80;
        let path_disp = sc.truncate_text(fonts, &dir_str, 11.5, (path_w - 36).max(20));
        let path_bg = if accent.is_light() {
            accent.input_bg
        } else {
            th::PATHBAR_DARK
        };
        sc.fill_rounded_rect(up_x + 56, up_y, path_w, 28, ITEM_R, path_bg, 255);
        #[cfg(feature = "icons")]
        let path_tx = {
            crate::icons::draw_symbol(
                sc,
                crate::icons::Symbol::Folder,
                up_x + 70,
                up_y + 14,
                13,
                accent.text_secondary,
            );
            up_x + 82
        };
        #[cfg(not(feature = "icons"))]
        let path_tx = up_x + 66;
        sc.draw_text(
            fonts,
            &path_disp,
            path_tx,
            up_y + 18,
            11.5,
            accent.text_primary,
        );

        // Borderless tonal file list container.
        let list_x = bx + SB_W + 12;
        let list_y = by + HDR_H + PATH_H + 6;
        let list_w = bw - SB_W - 24;
        let vis = Self::visible_rows(bh);
        let list_h = (vis as i32) * ROW_H;
        let list_bg = if accent.is_light() {
            accent.input_bg
        } else {
            accent.bg_deep
        };
        sc.fill_rounded_rect(list_x, list_y, list_w, list_h, VIEW_R, list_bg, 255);

        for row in 0..vis {
            let idx = self.scroll + row;
            let Some(e) = self.entries.get(idx) else {
                break;
            };
            let ry = list_y + (row as i32) * ROW_H;
            let sel = self.selected == Some(idx);
            let hov = self.hover == DialogHover::Row(idx);
            let row_tint = if accent.is_light() { 0x000000 } else { 0xFFFFFF };
            if sel {
                sc.fill_rounded_rect(
                    list_x + 4,
                    ry + 2,
                    list_w - 14,
                    ROW_H - 4,
                    ITEM_R,
                    row_tint,
                    if accent.is_light() { 23 } else { 28 },
                );
            } else if hov {
                sc.fill_rounded_rect(
                    list_x + 4,
                    ry + 2,
                    list_w - 14,
                    ROW_H - 4,
                    ITEM_R,
                    row_tint,
                    if accent.is_light() { 13 } else { 15 },
                );
            }
            if e.is_dir {
                // GNOME Nautilus two-tone blue folder (back tab #3584e4 + sky-blue front flap #99c1f1).
                sc.fill_rounded_rect(list_x + 12, ry + 7, 7, 5, 1, th::FOLDER_BLUE_BACK, 255);
                sc.fill_rounded_rect(list_x + 12, ry + 9, 14, 11, 2, th::FOLDER_BLUE_BACK, 255);
                sc.fill_rounded_rect(list_x + 12, ry + 11, 14, 9, 2, th::FOLDER_BLUE_FRONT, 255);
            } else {
                #[cfg(feature = "icons")]
                crate::icons::draw_symbol(
                    sc,
                    crate::icons::Symbol::File,
                    list_x + 19,
                    ry + ROW_H / 2,
                    14,
                    accent.text_muted,
                );
                #[cfg(not(feature = "icons"))]
                sc.fill_rounded_rect(list_x + 13, ry + 8, 12, 12, 3, accent.text_muted, 220);
            }
            let name_disp = sc.truncate_text(fonts, &e.name, 11.5, list_w - 102);
            sc.draw_text_w(
                fonts,
                &name_disp,
                list_x + 32,
                ry + 18,
                11.5,
                if sel && !accent.is_light() {
                    0xFFFFFF
                } else {
                    accent.text_primary
                },
                e.is_dir || sel,
            );
            if !e.is_dir {
                let sz = fmt_bytes(e.size);
                let sw = sc.measure_text(fonts, &sz, 10.5);
                sc.draw_text(
                    fonts,
                    &sz,
                    list_x + list_w - sw - 16,
                    ry + 18,
                    10.5,
                    accent.text_muted,
                );
            }
        }
        draw_vscrollbar(
            sc,
            list_x + list_w - 9,
            list_y + 6,
            list_h - 12,
            self.entries.len() as i32,
            vis as i32,
            self.scroll as i32,
            accent,
        );

        // Footer bar.
        let foot_y = by + bh - FOOT_H;
        let div_col = if accent.is_light() { 0x000006 } else { 0xFFFFFF };
        sc.fill_rect(bx + SB_W, foot_y, bw - SB_W, 1, div_col, 20);
        if self.mode == FileDialogMode::SaveFile {
            draw_input(
                sc,
                fonts,
                bx + SB_W + 12,
                foot_y + 11,
                bw - SB_W - 200,
                30,
                &self.filename,
                "Enter file name...",
                self.input_focused,
                accent,
            );
        }
        let ok_lbl = match self.mode {
            FileDialogMode::OpenFile => "Open",
            FileDialogMode::SaveFile => "Save",
            FileDialogMode::PickDir => "Select",
        };
        let ok_x = bx + bw - 94;
        let can_x = ok_x - 86;
        draw_outlined_btn(
            sc,
            fonts,
            can_x,
            foot_y + 11,
            78,
            30,
            "Cancel",
            self.hover == DialogHover::Cancel,
            accent,
        );
        if self.pending_replace.is_some() {
            draw_danger_btn(
                sc,
                fonts,
                ok_x,
                foot_y + 11,
                82,
                30,
                "Replace",
                self.hover == DialogHover::Confirm,
            );
        } else {
            draw_primary_btn(
                sc,
                fonts,
                ok_x,
                foot_y + 11,
                82,
                30,
                ok_lbl,
                self.hover == DialogHover::Confirm,
                accent,
            );
        }

        // Subtle outer rim (no heavy border).
        if accent.is_light() {
            sc.stroke_rounded_rect(bx, by, bw, bh, DIALOG_R, accent.border_subtle, 140);
        } else {
            sc.stroke_rounded_rect(bx, by, bw, bh, DIALOG_R, 0xFFFFFF, 22);
        }
    }
}

const MAX_DIALOG_ENTRIES: usize = 10_000;

pub fn list_dialog_entries(dir: &Path, ext_filter: &[String], dirs_only: bool) -> Vec<DialogEntry> {
    list_dialog_entries_capped(dir, ext_filter, dirs_only, MAX_DIALOG_ENTRIES)
}

fn list_dialog_entries_capped(
    dir: &Path,
    ext_filter: &[String],
    dirs_only: bool,
    max_entries: usize,
) -> Vec<DialogEntry> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for item in rd.flatten() {
        if out.len() >= max_entries {
            break;
        }
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = item.path();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let is_dir = meta.is_dir();
        if !is_dir && (dirs_only || !meta.is_file()) {
            continue;
        }
        if !is_dir && !ext_filter.is_empty() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if !ext_filter.iter().any(|f| f.eq_ignore_ascii_case(&ext)) {
                continue;
            }
        }
        out.push(DialogEntry {
            name,
            path,
            is_dir,
            size: meta.len(),
        });
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_validates_names_and_resets_clicks_on_navigation() {
        let dir = std::env::temp_dir().join(format!("rustx-dlg-save-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("folder")).unwrap();
        std::os::unix::fs::symlink("folder", dir.join("link")).unwrap();
        std::os::unix::fs::symlink("/dev/null", dir.join("device")).unwrap();
        let mut dlg = FileDialog::open(FileDialogMode::SaveFile, "", &dir, "", &[]);
        assert_eq!(dlg.entries.len(), 2);
        assert!(dlg.entries.iter().all(|e| e.is_dir));
        for name in ["", ".", "..", "../oops", "/absolute", "device"] {
            dlg.filename = name.into();
            assert!(matches!(dlg.try_confirm(), FileDialogOutcome::None));
        }
        dlg.filename = "test.txt".into();
        dlg.selected = Some(0);
        dlg.last_click = Some((0, std::time::Instant::now()));
        assert!(matches!(dlg.try_confirm(), FileDialogOutcome::None));
        assert!(dlg.last_click.is_none());
        assert!(
            matches!(dlg.try_confirm(), FileDialogOutcome::Confirmed(p) if p == dir.join("folder/test.txt"))
        );
        fs::write(dir.join("folder/test.txt"), "keep").unwrap();
        assert!(matches!(dlg.try_confirm(), FileDialogOutcome::None));
        assert!(dlg.pending_replace.is_some());
        dlg.handle_key(KEY_BACKSPACE, None);
        assert!(dlg.pending_replace.is_none());
        dlg.handle_key(0, Some('t'));
        assert!(matches!(dlg.try_confirm(), FileDialogOutcome::None));
        assert!(
            matches!(dlg.try_confirm(), FileDialogOutcome::Confirmed(p) if p == dir.join("folder/test.txt"))
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn file_dialog_lists_and_filters_entries() {
        let dir = PathBuf::from(format!("/tmp/rustx-dlg-test-{}", std::process::id()));
        let _ = fs::create_dir_all(dir.join("sub"));
        fs::write(dir.join("notes.txt"), b"hello").unwrap();
        fs::write(dir.join("photo.png"), b"png").unwrap();

        let all = list_dialog_entries(&dir, &[], false);
        assert_eq!(all[0].name, "sub");
        assert!(all[0].is_dir);
        assert_eq!(all.len(), 3);

        let txt_only = list_dialog_entries(&dir, &["txt".to_string()], false);
        assert_eq!(txt_only.len(), 2);
        assert_eq!(txt_only[1].name, "notes.txt");

        let dirs_only = list_dialog_entries(&dir, &[], true);
        assert_eq!(dirs_only.len(), 1);
        assert_eq!(dirs_only[0].name, "sub");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_dialog_caps_listed_entries() {
        assert_eq!(MAX_DIALOG_ENTRIES, 10_000);
        let dir = PathBuf::from(format!("/tmp/rustx-dlg-cap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for i in 0..10 {
            fs::write(dir.join(format!("f{i}.txt")), b"x").unwrap();
        }
        let capped = list_dialog_entries_capped(&dir, &[], false, 4);
        assert_eq!(capped.len(), 4);
        let _ = fs::remove_dir_all(&dir);
    }
}
