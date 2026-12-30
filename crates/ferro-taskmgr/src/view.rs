//! What the Task Manager shows and where its parts are: a Processes tab
//! (a list that sorts by any column, and End Process), a Performance tab
//! (meters and a minute of history for the processor, memory and each
//! graphics card) and a
//! Limits tab (the chosen program's priority, load and cores) and a Whole PC
//! tab (the cores of programs and of the desktop, the load, the speed).
//! The look is FerroOS's own Task Manager's. Pure geometry and pixels
//! (ferro-gfx), so it's the same in tests as on screen.

use crate::limits::{Change, Computer, Limits, KEEP_CORES, KEEP_MB, LOADS, PRIORITIES, SHARES, SPEEDS};
use ferro_gfx::{color, ellipsize, text_width, Bevel, Rect, Scrollbar, Surface, SCROLLBAR_W};
use ferro_sys::gpu::Gpu;
use ferro_ui::{button, default_button, Key};
use std::collections::VecDeque;

pub const W: i32 = 500;
pub const H: i32 = 400;
/// A minute of history, one sample a second.
pub const HISTORY_LEN: usize = 60;

const ROW_H: i32 = 14;
const HEADER_H: i32 = 18;
/// The columns and their widths; the first takes what's left.
const COLUMNS: [(&str, i32); 6] = [("Image Name", 0), ("User", 64), ("PID", 50), ("CPU", 38), ("Mem Usage", 88), ("RAM Budget", 84)];
const NCOLS: usize = COLUMNS.len();
const COL_CPU: usize = 3;
const COL_MEM: usize = 4;
#[allow(dead_code)]
pub const COL_BUDGET: usize = 5;

const GRAPH_BG: u32 = 0x000000;
const GRID: u32 = 0x008040;
const LIT: u32 = 0x00FF00;
const UNLIT: u32 = 0x006000;
const MEM_LINE: u32 = 0xFFFF00;
const GPU_LINE: u32 = 0x00FFFF;
/// The lowest a row of the Performance tab can be and still say something.
const PERF_ROW_H: i32 = 60;

/// One running program.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub pid: u32,
    pub ppid: u32,
    pub name: String,
    pub user: String,
    /// Share of the whole machine's processors, 0 to 100.
    pub cpu: f32,
    pub mem_kb: u64,
    /// RAM budget limit in KB, if set.
    pub mem_limit_kb: Option<u64>,
    /// Started through sandbox.
    pub sandboxed: bool,
    pub depth: usize,
    pub prefix: String,
}

/// Modal dialog for entering a process RAM budget.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetDialog {
    pub pid: u32,
    pub name: String,
    pub text: String,
    pub error: Option<String>,
}

/// Everything the window shows.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    /// 0 = Processes, 1 = Performance, 2 = Limits, 3 = Whole PC.
    pub tab: usize,
    pub sort_col: usize,
    pub sort_desc: bool,
    pub scroll: usize,
    pub selected: Option<u32>,
    pub rows: Vec<Row>,
    pub cpu: Option<f32>,
    /// Used and total, in KB.
    pub mem: Option<(u64, u64)>,
    pub uptime_secs: Option<u64>,
    pub cpu_history: VecDeque<f32>,
    pub mem_history: VecDeque<f32>,
    /// The graphics cards, while Performance shows, each with its history.
    pub gpus: Vec<(Gpu, VecDeque<f32>)>,
    /// With more cards than fit: the first one shown.
    pub first_gpu: usize,
    /// A line in the status bar, e.g. why something couldn't be ended.
    pub message: crate::limits::Said,
    /// In-window modal dialog for setting RAM quota.
    pub budget_dialog: Option<BudgetDialog>,
    /// Right-click process context menu.
    pub context_menu: Option<ContextMenu>,
    /// Whether related processes are shown as sub-trees.
    pub tree_view: bool,
    /// What's set for the selected program (read while Limits shows).
    pub limits: Option<Limits>,
    /// Whether each core does two things at a time (see limits::Cores).
    pub two_each: bool,
    /// What's set for the whole computer.
    pub computer: Computer,
    /// The cores ticked for programs and the desktop, before Apply.
    pub chosen: Option<(Vec<bool>, Vec<bool>)>,
    /// With more cores than buttons: 0 shows them all, many to a button,
    /// and each page after it some of them, one by one.
    pub page: usize,
    /// The page number being typed.
    pub page_text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessAction {
    EndProcess,
    Limits,
    Unfreeze,
    SetBudget,
    RemoveBudget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub label: Option<&'static str>,
    pub action: Option<ProcessAction>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMenu {
    pub x: i32,
    pub y: i32,
    pub pid: u32,
    pub items: Vec<ContextMenuItem>,
}

impl ContextMenu {
    pub fn for_process(x: i32, y: i32, pid: u32) -> Self {
        Self {
            x,
            y,
            pid,
            items: vec![
                ContextMenuItem { label: Some("End Process"), action: Some(ProcessAction::EndProcess) },
                ContextMenuItem { label: None, action: None },
                ContextMenuItem { label: Some("Priority & Limits"), action: Some(ProcessAction::Limits) },
                ContextMenuItem { label: Some("Unfreeze"), action: Some(ProcessAction::Unfreeze) },
                ContextMenuItem { label: None, action: None },
                ContextMenuItem { label: Some("Set RAM Budget..."), action: Some(ProcessAction::SetBudget) },
                ContextMenuItem { label: Some("Remove RAM Budget"), action: Some(ProcessAction::RemoveBudget) },
            ],
        }
    }

    pub fn rect(&self) -> Rect {
        let h = self.items.iter().map(|item| if item.label.is_some() { 20 } else { 6 }).sum::<i32>() + 6;
        Rect::new(self.x, self.y, 160, h)
    }

    pub fn hit(&self, x: i32, y: i32) -> Option<ProcessAction> {
        let r = self.rect();
        if !r.contains(x, y) {
            return None;
        }
        let mut cur_y = r.y + 3;
        for item in &self.items {
            let h = if item.label.is_some() { 20 } else { 6 };
            if y >= cur_y && y < cur_y + h {
                return item.action;
            }
            cur_y += h;
        }
        None
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            tab: 0,
            // Biggest memory users first.
            sort_col: COL_MEM,
            sort_desc: true,
            scroll: 0,
            selected: None,
            rows: Vec::new(),
            cpu: None,
            mem: None,
            uptime_secs: None,
            cpu_history: VecDeque::with_capacity(HISTORY_LEN),
            mem_history: VecDeque::with_capacity(HISTORY_LEN),
            gpus: Vec::new(),
            first_gpu: 0,
            message: "".into(),
            budget_dialog: None,
            context_menu: None,
            tree_view: true,
            limits: None,
            two_each: false,
            computer: Computer::default(),
            chosen: None,
            page: 0,
            page_text: None,
        }
    }
}

fn compare_rows(a: &Row, b: &Row, col: usize, desc: bool) -> std::cmp::Ordering {
    let o = match col {
        0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        1 => a.user.cmp(&b.user),
        2 => a.pid.cmp(&b.pid),
        COL_CPU => a.cpu.total_cmp(&b.cpu),
        COL_MEM => a.mem_kb.cmp(&b.mem_kb),
        _ => (a.sandboxed, a.mem_limit_kb).cmp(&(b.sandboxed, b.mem_limit_kb)),
    };
    let o = if desc { o.reverse() } else { o };
    o.then(a.pid.cmp(&b.pid))
}

pub fn build_process_tree(rows: Vec<Row>, sort_col: usize, sort_desc: bool) -> Vec<Row> {
    use std::collections::{HashMap, HashSet};

    let pids: HashSet<u32> = rows.iter().map(|r| r.pid).collect();
    let mut by_ppid: HashMap<u32, Vec<Row>> = HashMap::new();
    let mut roots: Vec<Row> = Vec::new();

    for row in rows {
        if row.ppid == 0 || row.ppid == 1 || !pids.contains(&row.ppid) || row.ppid == row.pid {
            roots.push(row);
        } else {
            by_ppid.entry(row.ppid).or_default().push(row);
        }
    }

    roots.sort_by(|a, b| compare_rows(a, b, sort_col, sort_desc));
    for children in by_ppid.values_mut() {
        children.sort_by(|a, b| compare_rows(a, b, sort_col, sort_desc));
    }

    let mut result = Vec::new();

    fn traverse(
        current: Row,
        depth: usize,
        is_last: bool,
        ancestors_last: &mut Vec<bool>,
        by_ppid: &mut HashMap<u32, Vec<Row>>,
        result: &mut Vec<Row>,
    ) {
        let mut prefix = String::new();
        if depth > 0 {
            for &anc_last in ancestors_last.iter().take(depth - 1) {
                if anc_last {
                    prefix.push_str("   ");
                } else {
                    prefix.push_str("│  ");
                }
            }
            if is_last {
                prefix.push_str("└─ ");
            } else {
                prefix.push_str("├─ ");
            }
        }

        let pid = current.pid;
        let mut row = current;
        row.depth = depth;
        row.prefix = prefix;
        result.push(row);

        if let Some(children) = by_ppid.remove(&pid) {
            let total = children.len();
            ancestors_last.push(is_last);
            for (idx, child) in children.into_iter().enumerate() {
                let last = idx + 1 == total;
                traverse(child, depth + 1, last, ancestors_last, by_ppid, result);
            }
            ancestors_last.pop();
        }
    }

    let mut ancestors_last = Vec::new();
    let total_roots = roots.len();
    for (idx, root) in roots.into_iter().enumerate() {
        let is_last = idx + 1 == total_roots;
        traverse(root, 0, is_last, &mut ancestors_last, &mut by_ppid, &mut result);
    }

    for (_, mut remaining) in by_ppid {
        result.append(&mut remaining);
    }

    result
}

impl State {
    /// Takes in a fresh sample; the list keeps its order and selection.
    pub fn update(&mut self, mut rows: Vec<Row>, cpu: Option<f32>, mem: Option<(u64, u64)>, uptime_secs: Option<u64>) {
        if self.tree_view {
            self.rows = build_process_tree(rows, self.sort_col, self.sort_desc);
        } else {
            let (col, desc) = (self.sort_col, self.sort_desc);
            rows.sort_by(|a, b| compare_rows(a, b, col, desc));
            self.rows = rows;
        }
        if self.selected.is_some_and(|pid| !self.rows.iter().any(|r| r.pid == pid)) {
            self.selected = None;
            if self.budget_dialog.as_ref().is_some_and(|d| !self.rows.iter().any(|r| r.pid == d.pid)) {
                self.budget_dialog = None;
            }
        }
        (self.cpu, self.mem, self.uptime_secs) = (cpu, mem, uptime_secs);
        push(&mut self.cpu_history, cpu.unwrap_or(0.0) / 100.0);
        push(&mut self.mem_history, mem.map_or(0.0, |(used, total)| used as f32 / total.max(1) as f32));
    }

    /// Takes in what the graphics cards do now.
    pub fn update_gpus(&mut self, now: Vec<Gpu>) {
        self.gpus.resize_with(now.len(), Default::default);
        for ((gpu, history), now) in self.gpus.iter_mut().zip(now) {
            push(history, now.load.unwrap_or(0.0) / 100.0);
            *gpu = now;
        }
    }

    /// A click on a column's header: sort by it, or turn the order round.
    pub fn sort_by(&mut self, col: usize) {
        if self.sort_col == col {
            self.sort_desc = !self.sort_desc;
        } else {
            self.sort_col = col;
            // Numbers biggest first, text A to Z.
            self.sort_desc = col >= COL_CPU;
        }
        let rows = std::mem::take(&mut self.rows);
        let (cpu, mem, up) = (self.cpu, self.mem, self.uptime_secs);
        // Sorting again mustn't count as a new moment in the history.
        let (ch, mh) = (self.cpu_history.clone(), self.mem_history.clone());
        self.update(rows, cpu, mem, up);
        (self.cpu_history, self.mem_history) = (ch, mh);
    }

    /// Moves the selection up or down the list, scrolling to keep it seen.
    pub fn step(&mut self, down: bool, w: i32, h: i32) {
        if self.tab == 1 {
            return self.scroll_by(if down { 1 } else { -1 }, w, h);
        }
        if self.rows.is_empty() {
            return;
        }
        let at = self.selected.and_then(|pid| self.rows.iter().position(|r| r.pid == pid));
        let next = match (at, down) {
            (None, _) => 0,
            (Some(i), true) => (i + 1).min(self.rows.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.selected = Some(self.rows[next].pid);
        let visible = layout(w, h, self).visible;
        if next < self.scroll {
            self.scroll = next;
        } else if next >= self.scroll + visible {
            self.scroll = next + 1 - visible;
        }
    }

    pub fn scroll_by(&mut self, lines: i32, w: i32, h: i32) {
        if self.tab == 1 {
            let (first, shown) = gpus_shown(layout(w, h, self).panel.inset(10), self);
            self.first_gpu = first.saturating_add_signed(lines.signum() as isize).min(self.gpus.len() - shown);
            return;
        }
        let most = self.rows.len().saturating_sub(layout(w, h, self).visible);
        self.scroll = (self.scroll as i64 + i64::from(lines)).clamp(0, most as i64) as usize;
    }

    /// Whether End Process has something it may end. Never process 1:
    /// that's the system itself.
    pub fn can_end(&self) -> bool {
        self.tab == 0 && self.selected.is_some_and(|pid| pid > 1) && self.budget_dialog.is_none()
    }

    /// Whether Set Budget has a user process selected.
    #[allow(dead_code)]
    pub fn can_budget(&self) -> bool {
        self.tab == 0 && self.selected.is_some_and(|pid| pid > 1) && self.budget_dialog.is_none()
    }

    /// Opens the RAM budget input modal for the selected process.
    pub fn open_budget_dialog(&mut self) {
        let Some(pid) = self.selected else { return };
        let Some(row) = self.rows.iter().find(|r| r.pid == pid) else { return };
        let current_text = match row.mem_limit_kb {
            Some(kb) => {
                let mb = (kb + 512) / 1024;
                if mb >= 1024 && mb % 1024 == 0 {
                    format!("{}G", mb / 1024)
                } else {
                    format!("{mb}M")
                }
            }
            None => String::new(),
        };
        self.budget_dialog = Some(BudgetDialog { pid, name: row.name.clone(), text: current_text, error: None });
    }

    pub fn close_budget_dialog(&mut self) {
        self.budget_dialog = None;
    }
}

impl State {
    /// How many cores the tab shown is about.
    fn cores(&self) -> usize {
        if self.tab == 3 {
            self.computer.programs.len()
        } else {
            self.limits.as_ref().map_or(0, |l| l.cores.len())
        }
    }

    /// The last page of the cores: 0 where they all fit.
    pub fn pages(&self) -> usize {
        match self.cores() {
            n if n <= MOST_SINGLE => 0,
            n => n.div_ceil(PAGE),
        }
    }

    /// A key for the page number; whether it was one. A digit starts it,
    /// Enter goes there (past the last: to the last), Escape leaves it.
    pub fn page_key(&mut self, key: Key) -> bool {
        if self.tab < 2 || self.pages() == 0 {
            self.page_text = None;
            return false;
        }
        match (key, &mut self.page_text) {
            (Key::Char(c), text) if c.is_ascii_digit() => {
                let text = text.get_or_insert_with(String::new);
                if text.len() < 4 {
                    text.push(c);
                }
            }
            (_, None) => return false,
            (Key::Backspace, Some(text)) => _ = text.pop(),
            (Key::Enter, Some(text)) => {
                self.page = text.parse().unwrap_or(self.page).min(self.pages());
                self.page_text = None;
            }
            (Key::Escape, _) => self.page_text = None,
            // Another key does nothing: E would end the program.
            _ => {}
        }
        true
    }
}

fn push(history: &mut VecDeque<f32>, v: f32) {
    if history.len() == HISTORY_LEN {
        history.pop_front();
    }
    history.push_back(v);
}

/// What a click lands on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Tab(usize),
    Header(usize),
    /// A program in the list, by its process number.
    Row(u32),
    End,
    ToggleTree,
    BudgetOk,
    BudgetCancel,
    /// The page number, to type another.
    PageField,
    /// In Limits: something to set for the selected program, or for all.
    Change(usize),
    ContextMenuAction(ProcessAction),
    DismissMenu,
    ScrollUp,
    ScrollDown,
    /// The scrollbar's track above (`false`) or below (`true`) its thumb.
    Page(bool),
    Nothing,
}

struct Layout {
    tabs: [Rect; 4],
    panel: Rect,
    list: Rect,
    headers: [Rect; NCOLS],
    rows: Rect,
    visible: usize,
    scroll: usize,
    scrollbar: Scrollbar,
    tree_button: Rect,
    end_button: Rect,
    status: Rect,
    dialog_rect: Option<Rect>,
    dialog_ok: Option<Rect>,
    dialog_cancel: Option<Rect>,
}

fn layout(w: i32, h: i32, st: &State) -> Layout {
    let (w, h) = (w.max(320), h.max(200));
    let tabs = [Rect::new(6, 6, 84, 20), Rect::new(90, 6, 104, 20), Rect::new(194, 6, 64, 20), Rect::new(258, 6, 84, 20)];
    let status = Rect::new(2, h - 22, w - 4, 20);
    let panel = Rect::new(2, 24, w - 4, status.y - 4 - 24);
    let p = panel.inset(8);
    let tree_button = Rect::new(p.x, p.bottom() - 23, 90, 23);
    let end_button = Rect::new(p.right() - 100, p.bottom() - 23, 100, 23);
    let list = Rect::new(p.x, p.y, p.w, p.h - 31);
    let inner = list.inset(2);
    let fixed: i32 = COLUMNS.iter().map(|c| c.1).sum();
    let mut headers = [Rect::default(); NCOLS];
    let mut x = inner.x;
    for (k, (_, cw)) in COLUMNS.iter().enumerate() {
        let cw = if k == 0 { inner.w - SCROLLBAR_W - fixed } else { *cw };
        headers[k] = Rect::new(x, inner.y, cw, HEADER_H);
        x += cw;
    }
    let rows = Rect::new(inner.x, inner.y + HEADER_H, inner.w - SCROLLBAR_W, inner.h - HEADER_H);
    let visible = (rows.h / ROW_H).max(1) as usize;
    let scroll = st.scroll.min(st.rows.len().saturating_sub(visible));
    let scrollbar = Scrollbar::layout(Rect::new(rows.right(), rows.y, SCROLLBAR_W, rows.h), scroll, visible, st.rows.len());

    let (dialog_rect, dialog_ok, dialog_cancel) = if st.budget_dialog.is_some() {
        let (dw, dh) = (340, 150);
        let dr = Rect::new((w - dw) / 2, (h - dh) / 2, dw, dh);
        let ok = Rect::new(dr.right() - 165, dr.bottom() - 30, 72, 22);
        let cancel = Rect::new(dr.right() - 85, dr.bottom() - 30, 72, 22);
        (Some(dr), Some(ok), Some(cancel))
    } else {
        (None, None, None)
    };

    Layout { tabs, panel, list, headers, rows, visible, scroll, scrollbar, tree_button, end_button, status, dialog_rect, dialog_ok, dialog_cancel }
}

pub fn hit_row(w: i32, h: i32, st: &State, x: i32, y: i32) -> Option<u32> {
    if st.tab != 0 || st.budget_dialog.is_some() {
        return None;
    }
    let l = layout(w, h, st);
    if l.rows.contains(x, y) {
        let i = l.scroll + ((y - l.rows.y) / ROW_H) as usize;
        return st.rows.get(i).map(|r| r.pid);
    }
    None
}

pub fn hit(w: i32, h: i32, st: &State, x: i32, y: i32) -> Hit {
    let l = layout(w, h, st);
    if let Some(menu) = &st.context_menu {
        if let Some(act) = menu.hit(x, y) {
            return Hit::ContextMenuAction(act);
        }
        return Hit::DismissMenu;
    }
    if st.budget_dialog.is_some() {
        if let Some(ok) = l.dialog_ok {
            if ok.contains(x, y) {
                return Hit::BudgetOk;
            }
        }
        if let Some(cancel) = l.dialog_cancel {
            if cancel.contains(x, y) {
                return Hit::BudgetCancel;
            }
        }
        return Hit::Nothing;
    }
    if let Some(i) = l.tabs.iter().position(|t| t.contains(x, y)) {
        return Hit::Tab(i);
    }
    if st.tab >= 2 {
        if pager(l.panel.inset(10), st).is_some_and(|p| p.field.contains(x, y)) {
            return Hit::PageField;
        }
        return limit_buttons(l.panel.inset(10), st).iter().position(|b| b.enabled && b.rect.contains(x, y)).map_or(Hit::Nothing, Hit::Change);
    }
    if st.tab != 0 {
        return Hit::Nothing;
    }
    if let Some(i) = l.headers.iter().position(|r| r.contains(x, y)) {
        return Hit::Header(i);
    }
    if l.tree_button.contains(x, y) {
        return Hit::ToggleTree;
    }
    if l.end_button.contains(x, y) {
        return Hit::End;
    }
    if l.scrollbar.up.contains(x, y) {
        return Hit::ScrollUp;
    }
    if l.scrollbar.down.contains(x, y) {
        return Hit::ScrollDown;
    }
    if l.scrollbar.track.contains(x, y) {
        return Hit::Page(y >= l.scrollbar.thumb.y);
    }
    if l.rows.contains(x, y) {
        let i = l.scroll + ((y - l.rows.y) / ROW_H) as usize;
        return st.rows.get(i).map_or(Hit::Nothing, |r| Hit::Row(r.pid));
    }
    Hit::Nothing
}

/// How many list rows a page of the scrollbar moves.
pub fn page(w: i32, h: i32, st: &State) -> i32 {
    layout(w, h, st).visible as i32
}

/// `1234567` -> `1,234,567`.
pub fn group_digits(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Memory in a few characters: "812M", "30.6G", "6144G", "12.0T".
fn short(kb: u64) -> String {
    let (m, g) = (mb(kb), kb as f64 / 1_048_576.0);
    match g {
        _ if m < 10_000 => format!("{m}M"),
        g if g < 99.95 => format!("{g:.1}G"),
        g if g < 10_000.0 => format!("{g:.0}G"),
        g => format!("{:.1}T", g / 1024.0),
    }
}

fn mb(kb: u64) -> u64 {
    (kb + 512) / 1024
}

/// Draws the whole window, `w` x `h`.
pub fn draw(s: &mut Surface, w: i32, h: i32, st: &State) {
    use color::{BLACK, FACE, SHADOW, WHITE};
    s.fill(Rect::new(0, 0, w, h), FACE);
    let l = layout(w, h, st);

    // The selected tab is taller and joins the panel under it.
    s.bevel(l.panel, Bevel::Window);
    for (k, (tab, label)) in l.tabs.iter().zip(["Processes", "Performance", "Limits", "Whole PC"]).enumerate() {
        let r = if st.tab == k { Rect::new(tab.x - 2, tab.y - 2, tab.w + 4, tab.h + 3) } else { *tab };
        s.fill(r, FACE);
        s.hline(r.x + 1, r.y, r.w - 2, WHITE);
        s.vline(r.x, r.y + 1, r.h - 1, WHITE);
        s.vline(r.right() - 1, r.y + 1, r.h - 1, BLACK);
        s.vline(r.right() - 2, r.y + 1, r.h - 1, SHADOW);
        s.text(r.x + (r.w - text_width(label)) / 2, r.y + 7, label, BLACK);
    }

    if st.tab == 0 {
        draw_processes(s, st, &l);
    } else if st.tab == 3 {
        draw_computer(s, st, l.panel.inset(10));
    } else if st.tab == 2 {
        draw_limits(s, st, l.panel.inset(10));
    } else {
        draw_performance(s, st, l.panel.inset(10));
    }

    // Modal budget dialog if active
    if st.budget_dialog.is_some() {
        draw_budget_dialog(s, st, &l);
    }

    // The status bar: three sunken fields.
    let cpu = st.cpu.map_or("--".into(), |c| format!("{c:.0}%"));
    let mem = st.mem.map_or("n/a".into(), |(u, t)| format!("{} / {}", short(u), short(t)));
    let first = if st.message.is_empty() { format!("Processes: {}", st.rows.len()) } else { st.message.to_string() };
    // A message gets the room of two fields.
    let widths = if st.message.is_empty() { [1, 1, 1] } else { [2, 0, 1] };
    let unit = l.status.w / 3;
    let mut x = l.status.x;
    for (text, span) in [first, format!("CPU: {cpu}"), format!("Mem: {mem}")].iter().zip(widths) {
        if span == 0 {
            continue;
        }
        let r = Rect::new(x, l.status.y, unit * span - 2, l.status.h);
        s.bevel(r, Bevel::Field);
        s.text(r.x + 4, r.y + 6, &ellipsize(text, ((r.w - 8) / 8).max(0) as usize), BLACK);
        x += unit * span;
    }

    // Right-click context menu if active
    if st.context_menu.is_some() {
        draw_context_menu(s, st, w, h);
    }
}

fn draw_context_menu(s: &mut Surface, st: &State, w: i32, h: i32) {
    let Some(menu) = &st.context_menu else { return };
    let r = menu.rect();
    let mx = r.x.clamp(2, (w - r.w - 4).max(2));
    let my = r.y.clamp(2, (h - r.h - 4).max(2));
    let mr = Rect::new(mx, my, r.w, r.h);

    s.fill(mr, color::FACE);
    s.bevel(mr, Bevel::Window);

    let mut item_y = mr.y + 3;
    for item in &menu.items {
        if let Some(label) = item.label {
            let item_rect = Rect::new(mr.x + 3, item_y, mr.w - 6, 20);
            s.text(item_rect.x + 8, item_rect.y + 4, label, color::BLACK);
            item_y += 20;
        } else {
            s.etched_hline(mr.x + 4, item_y + 2, mr.w - 8);
            item_y += 6;
        }
    }
}

fn draw_processes(s: &mut Surface, st: &State, l: &Layout) {
    use color::{BLACK, NAVY, WHITE};
    s.fill(l.list, WHITE);
    s.bevel(l.list, Bevel::Sunken);
    for (k, (r, (label, _))) in l.headers.iter().zip(COLUMNS).enumerate() {
        s.button(*r, false);
        let shown = ellipsize(label, ((r.w - 8) / 8).max(0) as usize);
        if st.sort_col == k {
            s.text_bold(r.x + 4, r.y + 5, &shown, BLACK);
        } else {
            s.text(r.x + 4, r.y + 5, &shown, BLACK);
        }
    }
    // The blank header above the scrollbar.
    s.button(Rect::new(l.rows.right(), l.headers[0].y, SCROLLBAR_W, HEADER_H), false);

    for (k, p) in st.rows.iter().skip(l.scroll).take(l.visible).enumerate() {
        let y = l.rows.y + k as i32 * ROW_H;
        let selected = st.selected == Some(p.pid);
        let fg = if selected { WHITE } else { BLACK };
        if selected {
            s.fill(Rect::new(l.rows.x, y, l.rows.w, ROW_H), NAVY);
        }
        let room = |col: usize| ((l.headers[col].w - 8) / 8).max(0) as usize;
        let disp_name = if p.prefix.is_empty() { p.name.clone() } else { format!("{}{}", p.prefix, p.name) };
        s.text(l.headers[0].x + 4, y + 3, &ellipsize(&disp_name, room(0)), fg);
        s.text(l.headers[1].x + 4, y + 3, &ellipsize(&p.user, room(1)), fg);
        let budget_str = match (p.mem_limit_kb, p.sandboxed) {
            (Some(kb), _) => format!("{} MB", (kb + 512) / 1024),
            (None, true) => "none".into(),
            (None, false) => "-".into(),
        };
        let numbers = [p.pid.to_string(), format!("{:02.0}", p.cpu.min(99.0)), format!("{} K", group_digits(p.mem_kb)), budget_str];
        for (r, text) in l.headers[2..].iter().zip(numbers) {
            s.text(r.right() - 6 - text_width(&text), y + 3, &text, fg);
        }
    }
    s.scrollbar(&l.scrollbar, false, false);
    button(s, l.tree_button, if st.tree_view { "Flat View" } else { "Tree View" }, true);
    button(s, l.end_button, "End Process", st.can_end());
}

fn draw_budget_dialog(s: &mut Surface, st: &State, l: &Layout) {
    let Some(d) = &st.budget_dialog else { return };
    let Some(rect) = l.dialog_rect else { return };
    use color::{BLACK, FACE, RED, WHITE};

    s.fill(rect, FACE);
    s.bevel(rect, Bevel::Window);

    let title_bar = Rect::new(rect.x + 3, rect.y + 3, rect.w - 6, 18);
    s.fill(title_bar, color::NAVY);
    s.text(title_bar.x + 5, title_bar.y + 3, "RAM Budget", WHITE);

    let app_label = format!("Process: {} (PID {})", ellipsize(&d.name, 22), d.pid);
    s.text(rect.x + 12, rect.y + 28, &app_label, BLACK);
    s.text(rect.x + 12, rect.y + 44, "Memory limit (e.g. 512M, 2G, or none):", BLACK);

    let field = Rect::new(rect.x + 12, rect.y + 62, rect.w - 24, 22);
    s.fill(field, WHITE);
    s.bevel(field, Bevel::Sunken);
    s.text(field.x + 5, field.y + 5, &d.text, BLACK);
    let caret_x = field.x + 5 + text_width(&d.text);
    s.vline(caret_x, field.y + 4, 14, BLACK);

    if let Some(err) = &d.error {
        s.text(rect.x + 12, rect.y + 90, err, RED);
    }

    if let Some(ok_r) = l.dialog_ok {
        default_button(s, ok_r, "OK", true);
    }
    if let Some(cancel_r) = l.dialog_cancel {
        button(s, cancel_r, "Cancel", true);
    }
}

/// A button of the Limits tab: what it's called, whether it's what's set
/// now, and what it asks for.
struct LimitButton {
    rect: Rect,
    label: String,
    on: bool,
    /// Of the cores it stands for, how many are on, if not all or none.
    some: Option<f32>,
    /// The first of the cores it stands for, if more than one.
    many: Option<usize>,
    enabled: bool,
    change: Change,
}

/// The selected program's name and number, if it can be limited.
fn limited(st: &State) -> Option<(&str, u32)> {
    let row = st.rows.iter().find(|r| Some(r.pid) == st.selected && r.pid > 1)?;
    Some((&row.name, row.pid))
}

/// As many cores as get a button each at once, and how many a page has when
/// there are more.
const MOST_SINGLE: usize = 64;
const PAGE: usize = 32;

/// Buttons for the cores, in `area` (four rows): one for each, or on a
/// computer with more than fit, one for every four, eight... on page 0 and
/// one for each on the others. For each button: where it is, its label, and
/// its cores (first, how many).
fn core_grid(area: Rect, n: usize, page: usize) -> Vec<(Rect, String, usize, usize)> {
    let first = page.saturating_sub(1) * PAGE;
    let (first, len) = if page == 0 || n <= MOST_SINGLE || first >= n { (0, n) } else { (first, PAGE.min(n - first)) };
    // 16 to a row while the numbers fit, else 8.
    let wide = len > MOST_SINGLE || first + len > 100;
    let columns = if wide { 8 } else { 16 };
    let mut each = 1;
    while len.div_ceil(each) > columns * 4 {
        each *= 2;
    }
    let cw = area.w / columns as i32;
    let starts = || (first..first + len).step_by(each);
    let range = |c: usize| match each.min(first + len - c) {
        1 => c.to_string(),
        many => format!("{c}-{}", c + many - 1),
    };
    let fit = starts().all(|c| text_width(&range(c)) <= cw - 6);
    starts()
        .enumerate()
        .map(|(i, c)| {
            let rect = Rect::new(area.x + (i % columns) as i32 * cw, area.y + (i / columns) as i32 * 21, cw - 2, 20);
            (rect, if fit { range(c) } else { format!("{c}+") }, c, each.min(first + len - c))
        })
        .collect()
}

/// The cores' buttons, given what each asks for.
fn core_buttons(area: Rect, st: &State, set: &[bool], enabled: bool, change: impl Fn(Vec<bool>) -> Change) -> Vec<LimitButton> {
    let mut buttons: Vec<LimitButton> = core_grid(area, set.len(), st.page)
        .into_iter()
        .map(|(rect, label, first, n)| {
            let on = set[first..first + n].iter().filter(|&&c| c).count();
            let mut new = set.to_vec();
            new[first..first + n].fill(on < n);
            let some = (on > 0 && on < n).then_some(on as f32 / n as f32);
            LimitButton { rect, label, on: on == n && enabled, some, many: (n > 1).then_some(first), enabled, change: change(new) }
        })
        .collect();
    if st.page > 0 && set.len() > MOST_SINGLE {
        let rect = Rect::new(area.x - 74, area.y + 42, 70, 20);
        buttons.push(LimitButton { rect, label: "Back".into(), on: false, some: None, many: None, enabled: true, change: Change::Open(0) });
    }
    buttons
}

/// The line under the cores: Page [<] [ 11 ] [>] of 32.
struct Pager {
    at: Rect,
    back: Rect,
    field: Rect,
    on: Rect,
}

/// Where that line is, on a computer with more cores than fit.
fn pager(p: Rect, st: &State) -> Option<Pager> {
    if st.pages() == 0 {
        return None;
    }
    let (x, y) = if st.tab == 3 {
        let cores = computer_boxes(p).0;
        (cores.x + 8, cores.bottom() - 27)
    } else {
        let program = program_box(p);
        (program.x + 80, program.y + 216)
    };
    let part = |from: i32, w: i32| Rect::new(x + from, y, w, 20);
    Some(Pager { at: part(0, 380), back: part(38, 20), field: part(60, 40), on: part(102, 20) })
}

fn page_buttons(p: Rect, st: &State) -> Vec<LimitButton> {
    let Some(at) = pager(p, st) else { return Vec::new() };
    let one = |rect, label: &str, enabled, page| LimitButton {
        rect,
        label: label.into(),
        on: false,
        some: None,
        many: None,
        enabled,
        change: Change::Open(page),
    };
    vec![one(at.back, "<", st.page > 0, st.page.saturating_sub(1)), one(at.on, ">", st.page < st.pages(), st.page + 1)]
}

fn draw_pager(s: &mut Surface, st: &State, p: Rect) {
    use color::BLACK;
    let Some(at) = pager(p, st) else { return };
    let y = at.at.y + 6;
    s.text(at.at.x, y, "Page", BLACK);
    s.fill(at.field, color::WHITE);
    s.bevel(at.field, Bevel::Sunken);
    let text = st.page_text.clone().unwrap_or_else(|| st.page.to_string());
    s.text(at.field.x + 4, y, &text, BLACK);
    if st.page_text.is_some() {
        s.vline(at.field.x + 4 + text_width(&text), at.field.y + 4, 12, BLACK);
    }
    s.text(at.at.x + 128, y, &format!("of {}", st.pages()), BLACK);
    let hint = if st.page == 0 { "Or right-click a button" } else { "0 shows all the cores" };
    s.text(at.at.x + 184, y, hint, BLACK);
}

/// The page to open for a right-click there: the one with that button's cores.
pub fn page_at(w: i32, h: i32, st: &State, x: i32, y: i32) -> Option<usize> {
    let button = limit_buttons(layout(w, h, st).panel.inset(10), st).into_iter().find(|b| b.rect.contains(x, y))?;
    Some(button.many? / PAGE + 1)
}

/// The one program's part of the Limits tab.
fn program_box(p: Rect) -> Rect {
    Rect::new(p.x, p.y + 6, p.w, p.h - 8)
}

fn limit_buttons(p: Rect, st: &State) -> Vec<LimitButton> {
    if st.tab == 3 {
        return computer_buttons(p, st);
    }
    let program = program_box(p);
    let (x, right) = (program.x + 80, program.right() - 8);
    let mut buttons = page_buttons(p, st);
    let now = st.limits.clone().unwrap_or_default();
    let enabled = st.limits.is_some() && limited(st).is_some();
    let pid = limited(st).map_or(0, |(_, pid)| pid);
    let fifth = (right - x) / 5;
    for (k, (_, label)) in PRIORITIES.iter().enumerate() {
        let rect = Rect::new(x + k as i32 * fifth, program.y + 28, fifth - 4, 22);
        buttons.push(LimitButton {
            rect,
            label: (*label).into(),
            on: enabled && now.priority == k,
            some: None,
            many: None,
            enabled,
            change: Change::Priority(pid, k),
        });
    }
    for (k, (share, label)) in SHARES.iter().enumerate() {
        let rect = Rect::new(x + k as i32 * fifth, program.y + 53, fifth - 4, 22);
        buttons.push(LimitButton {
            rect,
            label: (*label).into(),
            on: enabled && now.share == *share,
            some: None,
            many: None,
            enabled,
            change: Change::Share(pid, *share),
        });
    }
    // Kept for it alone: no more than half of what there is.
    for (k, (mb, label)) in KEEP_MB.iter().enumerate() {
        let rect = Rect::new(x + k as i32 * fifth, program.y + 78, fifth - 4, 22);
        let enabled = enabled && u64::from(*mb) * 2048 <= st.mem.map_or(0, |(_, total)| total);
        buttons.push(LimitButton {
            rect,
            label: (*label).into(),
            on: enabled && now.kept_mb == *mb,
            some: None,
            many: None,
            enabled,
            change: Change::KeepMemory(pid, *mb),
        });
    }
    for (k, (n, label)) in KEEP_CORES.iter().enumerate() {
        let rect = Rect::new(x + k as i32 * fifth, program.y + 103, fifth - 4, 22);
        let enabled = enabled && *n as usize * 2 <= st.computer.programs.iter().filter(|&&c| c).count();
        buttons.push(LimitButton {
            rect,
            label: (*label).into(),
            on: enabled && now.kept_cores == *n,
            some: None,
            many: None,
            enabled,
            change: Change::KeepCores(pid, *n),
        });
    }
    let top = program.y + 129;
    for mut b in core_buttons(Rect::new(x, top, right - x, 84), st, &now.cores, enabled, |cores| Change::Cores(pid, cores)) {
        // The last one stays: a program with no core can't run.
        b.enabled &= !matches!(&b.change, Change::Cores(_, cores) if !cores.contains(&true));
        buttons.push(b);
    }
    let every = Rect::new(program.x + 8, top + 21, 40, 20);
    let limited_cores = now.cores.contains(&false);
    buttons.push(LimitButton {
        rect: every,
        label: "All".into(),
        on: false,
        some: None,
        many: None,
        enabled: enabled && limited_cores,
        change: Change::Cores(pid, vec![true; now.cores.len()]),
    });
    let unfreeze = Rect::new(program.x + 8, program.bottom() - 32, 84, 24);
    buttons.push(LimitButton { rect: unfreeze, label: "Unfreeze".into(), on: false, some: None, many: None, enabled, change: Change::Unfreeze(pid) });
    buttons
}

/// The Whole PC tab's two boxes: the cores, then the load and speed.
fn computer_boxes(p: Rect) -> (Rect, Rect) {
    let cores = Rect::new(p.x, p.y + 6, p.w, 226);
    (cores, Rect::new(p.x, cores.bottom() + 10, p.w, 70))
}

fn computer_buttons(p: Rect, st: &State) -> Vec<LimitButton> {
    let (cores, rest) = computer_boxes(p);
    let (x, right) = (cores.x + 80, cores.right() - 8);
    let now = &st.computer;
    let (programs, desktop) = st.chosen.clone().unwrap_or((now.programs.clone(), now.desktop.clone()));
    let mut buttons = page_buttons(p, st);
    for (which, set) in [&programs, &desktop].into_iter().enumerate() {
        let top = cores.y + 16 + which as i32 * 90;
        let with = |new: Vec<bool>| if which == 0 { Change::Choose(new, desktop.clone()) } else { Change::Choose(programs.clone(), new) };
        buttons.extend(core_buttons(Rect::new(x, top, right - x, 84), st, set, true, with));
        for (k, (label, on)) in [("All", true), ("None", false)].into_iter().enumerate() {
            let rect = Rect::new(cores.x + 6 + k as i32 * 32, top + 21, 30 + k as i32 * 8, 20);
            buttons.push(LimitButton {
                rect,
                label: label.into(),
                on: false,
                some: None,
                many: None,
                enabled: set.contains(&!on),
                change: with(vec![on; set.len()]),
            });
        }
    }
    let changed = programs != now.programs || desktop != now.desktop;
    buttons.push(LimitButton {
        rect: Rect::new(right - 76, cores.bottom() - 28, 72, 22),
        label: "Apply".into(),
        on: false,
        some: None,
        many: None,
        // Neither can do without any.
        enabled: changed && programs.contains(&true) && desktop.contains(&true),
        change: Change::Computer(programs, desktop),
    });
    let fifth = (right - x) / 5;
    for (k, (load, label)) in LOADS.iter().enumerate() {
        let rect = Rect::new(x + k as i32 * fifth, rest.y + 14, fifth - 4, 22);
        buttons.push(LimitButton {
            rect,
            label: (*label).into(),
            on: now.load == *load,
            some: None,
            many: None,
            enabled: true,
            change: Change::Load(*load),
        });
    }
    for (k, (_, label)) in SPEEDS.iter().enumerate() {
        let rect = Rect::new(x + k as i32 * fifth, rest.y + 40, fifth - 4, 22);
        buttons.push(LimitButton {
            rect,
            label: (*label).into(),
            on: now.speed == Some(k),
            some: None,
            many: None,
            enabled: now.speed.is_some(),
            change: Change::Speed(k),
        });
    }
    buttons
}

/// What button `i` of the Limits or Whole PC tab asks for.
pub fn change(w: i32, h: i32, st: &State, i: usize) -> Option<Change> {
    limit_buttons(layout(w, h, st).panel.inset(10), st).into_iter().nth(i).map(|b| b.change)
}

fn draw_limit_buttons(s: &mut Surface, st: &State, p: Rect) {
    draw_pager(s, st, p);
    for b in limit_buttons(p, st) {
        if let Some(part) = b.some {
            // Some of its cores: a bar as long as how many.
            button(s, b.rect, &b.label, b.enabled);
            s.fill(Rect::new(b.rect.x + 3, b.rect.bottom() - 5, (((b.rect.w - 6) as f32 * part) as i32).max(1), 2), color::NAVY);
            continue;
        }
        if b.on {
            s.button(b.rect, true);
            s.text_bold(b.rect.x + (b.rect.w - text_width(&b.label)) / 2, b.rect.y + b.rect.h / 2 - 3, &b.label, color::BLACK);
        } else {
            button(s, b.rect, &b.label, b.enabled);
        }
    }
}

fn draw_limits(s: &mut Surface, st: &State, p: Rect) {
    use color::BLACK;
    let program = program_box(p);
    s.group_box(program, "One program, and what it started");
    let name = match limited(st) {
        Some((name, pid)) => format!("{} (PID {pid})", ellipsize(name, 36)),
        None => "Click a program in Processes first.".into(),
    };
    s.text_bold(program.x + 8, program.y + 14, &name, BLACK);
    for (label, y) in [("Priority", 35), ("CPU load", 60), ("Kept RAM", 85), ("Kept CPU", 110), ("May use", 135)] {
        s.text(program.x + 8, program.y + y, label, BLACK);
    }
    draw_limit_buttons(s, st, p);
    let note = program.bottom() - 30;
    s.text(program.x + 100, note, "Frozen because memory is full? This", BLACK);
    s.text(program.x + 100, note + 12, "gives it some, to save your work.", BLACK);
}

fn draw_computer(s: &mut Surface, st: &State, p: Rect) {
    use color::BLACK;
    let (cores, rest) = computer_boxes(p);
    s.group_box(cores, "Which cores (kept after a restart)");
    s.text(cores.x + 8, cores.y + 22, "Programs", BLACK);
    s.text(cores.x + 8, cores.y + 112, "Desktop", BLACK);
    if st.two_each && st.pages() == 0 {
        s.text(cores.x + 8, cores.bottom() - 21, "Real cores, each with both its threads.", BLACK);
    }
    s.group_box(rest, "How much (kept after a restart)");
    s.text(rest.x + 8, rest.y + 21, "Max load", BLACK);
    s.text(rest.x + 8, rest.y + 47, "Speed", BLACK);
    draw_limit_buttons(s, st, p);
}

/// How many graphics cards fit in the Performance tab, under the processor
/// and memory, and the first one shown.
fn gpus_shown(p: Rect, st: &State) -> (usize, usize) {
    let fit = ((p.h - 28) / (PERF_ROW_H + 8) - 2).max(0) as usize;
    let n = fit.min(st.gpus.len());
    (st.first_gpu.min(st.gpus.len() - n), n)
}

/// What there is to say about a card, over its graph.
fn about_gpu(g: &Gpu) -> Vec<String> {
    if g.asleep {
        return vec!["Switched off until something needs it.".into()];
    }
    let mem = g.mem.map(|(used, total)| format!("{} of {} MB", mb(used), mb(total)));
    let shared = g.shared_kb.map(|kb| format!("{} MB shared", mb(kb)));
    let temp = g.temp.map(|t| format!("{t} C"));
    let mut lines = vec![[mem, shared, temp].into_iter().flatten().collect::<Vec<_>>().join(", ")];
    // The others say it a second after they're first asked.
    if g.load.is_none() && !["amdgpu", "nvidia", "i915", "xe"].contains(&g.driver.as_str()) {
        lines.push("This driver can't tell how busy it is.".into());
        if g.driver == "nouveau" {
            lines.push("NVIDIA's own can: see Add Programs.".into());
        }
    }
    lines.retain(|l| !l.is_empty());
    lines
}

fn draw_performance(s: &mut Surface, st: &State, p: Rect) {
    let (first, shown) = gpus_shown(p, st);
    let rows = 2 + shown as i32;
    let row_h = (p.h - 36 - 8 * (rows - 1)) / rows;
    let mut y = p.y + 6;
    let mut draw_row = |s: &mut Surface, meter: &str, title: &str, frac: Option<f32>, label: &str, history: &VecDeque<f32>, line: u32| {
        let meter_box = Rect::new(p.x, y, 92, row_h);
        let graph_box = Rect::new(p.x + 100, y, p.w - 100, row_h);
        s.group_box(meter_box, meter);
        s.group_box(graph_box, &ellipsize(title, ((graph_box.w - 24) / 8).max(0) as usize));
        draw_meter(s, meter_box.inset(10), frac.unwrap_or(0.0), label);
        draw_graph(s, graph_box.inset(10), history, line);
        y += row_h + 8;
        graph_box.inset(10)
    };
    let percent = |load: Option<f32>| load.map_or("n/a".into(), |l| format!("{l:.0} %"));
    draw_row(s, "CPU Usage", "CPU Usage History", st.cpu.map(|c| c / 100.0), &percent(st.cpu), &st.cpu_history, LIT);
    let used = st.mem.map(|(u, t)| u as f32 / t.max(1) as f32);
    let label = st.mem.map_or("n/a".into(), |(u, _)| short(u));
    draw_row(s, "MEM Usage", "Memory Usage History", used, &label, &st.mem_history, MEM_LINE);
    for (k, (gpu, history)) in st.gpus.iter().enumerate().skip(first).take(shown) {
        let meter = if st.gpus.len() == 1 { "GPU Usage".into() } else { format!("GPU {}", k + 1) };
        let label = if gpu.asleep { "asleep".into() } else { percent(gpu.load) };
        let none = VecDeque::new();
        let history = if gpu.load.is_some() { history } else { &none };
        let graph = draw_row(s, &meter, &gpu.name, gpu.load.map(|l| l / 100.0), &label, history, GPU_LINE);
        for (i, text) in about_gpu(gpu).iter().enumerate() {
            let r = Rect::new(graph.x, graph.y + i as i32 * 12, text_width(text) + 6, 12);
            if r.bottom() <= graph.bottom() && r.w <= graph.w {
                s.fill(r, GRAPH_BG);
                s.text(r.x + 3, r.y + 2, text, LIT);
            }
        }
    }
    let ty = p.bottom() - 30;
    let uptime = st.uptime_secs.map_or("n/a".into(), |u| format!("{}:{:02}:{:02}", u / 3600, u / 60 % 60, u % 60));
    s.text(p.x, ty, &format!("Processes: {}    Up time: {uptime}", st.rows.len()), color::BLACK);
    let mem = st.mem.map_or("Memory: n/a".into(), |(u, t)| format!("Memory: {} of {} MB used", mb(u), mb(t)));
    s.text(p.x, ty + 14, &ellipsize(&mem, (p.w / 8).max(0) as usize), color::BLACK);
    if shown > 0 && shown < st.gpus.len() {
        let which = if shown == 1 { format!("{}", first + 1) } else { format!("{}-{}", first + 1, first + shown) };
        let more = format!("GPU {which} of {} (scroll)", st.gpus.len());
        s.text(p.right() - text_width(&more), ty + 14, &more, color::BLACK);
    }
}

/// An LED bar meter: two columns of segments lit from the bottom.
fn draw_meter(s: &mut Surface, r: Rect, frac: f32, label: &str) {
    s.fill(r, GRAPH_BG);
    let bars = Rect::new(r.x + r.w / 2 - 17, r.y + 4, 34, r.h - 20);
    let segments = (bars.h / 3).max(1);
    let lit = (segments as f32 * frac.clamp(0.0, 1.0)).round() as i32;
    for k in 0..segments {
        let y = bars.bottom() - (k + 1) * 3;
        let c = if k < lit { LIT } else { UNLIT };
        s.fill(Rect::new(bars.x, y, 16, 2), c);
        s.fill(Rect::new(bars.x + 18, y, 16, 2), c);
    }
    s.text(r.x + (r.w - text_width(label)) / 2, r.bottom() - 12, label, LIT);
}

/// A scrolling line graph, the newest sample at the right edge.
fn draw_graph(s: &mut Surface, r: Rect, history: &VecDeque<f32>, line: u32) {
    s.fill(r, GRAPH_BG);
    for gx in (r.x..r.right()).step_by(12) {
        s.vline(gx, r.y, r.h, GRID);
    }
    for gy in (r.y..r.bottom()).step_by(12) {
        s.hline(r.x, gy, r.w, GRID);
    }
    let y_of = |v: f32| r.bottom() - 1 - (v.clamp(0.0, 1.0) * (r.h - 1) as f32) as i32;
    let step = (r.w - 1) as f32 / (HISTORY_LEN - 1) as f32;
    let first = HISTORY_LEN - history.len();
    let pts: Vec<(i32, i32)> = history.iter().enumerate().map(|(k, v)| (r.x + ((first + k) as f32 * step) as i32, y_of(*v))).collect();
    for pair in pts.windows(2) {
        s.line(pair[0].0, pair[0].1, pair[1].0, pair[1].1, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(pid: u32, name: &str, cpu: f32, mem_kb: u64) -> Row {
        Row {
            pid,
            ppid: 1,
            name: name.into(),
            user: if pid < 100 { "root".into() } else { "ferro".into() },
            cpu,
            mem_kb,
            mem_limit_kb: if pid == 812 { Some(512 * 1024) } else { None },
            sandboxed: pid > 100,
            depth: 0,
            prefix: String::new(),
        }
    }

    fn sample() -> Vec<Row> {
        vec![row(1, "systemd", 0.0, 12_000), row(640, "Xorg", 3.0, 61_000), row(700, "ferro-wm", 1.0, 2_400), row(812, "steam", 40.0, 912_345)]
    }

    fn state() -> State {
        let mut st = State::default();
        st.update(sample(), Some(44.0), Some((2_000_000, 8_000_000)), Some(3725));
        st
    }

    fn names(st: &State) -> Vec<&str> {
        st.rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn sorts_by_any_column() {
        let mut st = state();
        assert_eq!(names(&st), ["steam", "Xorg", "systemd", "ferro-wm"], "most memory first");
        st.sort_by(0);
        assert_eq!(names(&st), ["ferro-wm", "steam", "systemd", "Xorg"], "by name, capitals not first");
        st.sort_by(0);
        assert_eq!(names(&st), ["Xorg", "systemd", "steam", "ferro-wm"]);
        st.sort_by(COL_CPU);
        assert_eq!(names(&st)[0], "steam");
        st.sort_by(COL_BUDGET);
        assert_eq!(names(&st)[0], "steam");
        // Sorting isn't a new second on the graphs.
        assert_eq!(st.cpu_history.len(), 1);
    }

    #[test]
    fn keeps_a_minute_of_history() {
        let mut st = State::default();
        for i in 0..100 {
            st.update(Vec::new(), Some(i as f32), Some((1, 2)), None);
        }
        assert_eq!(st.cpu_history.len(), HISTORY_LEN);
        assert_eq!(st.cpu_history.back(), Some(&0.99));
        assert_eq!(st.mem_history.back(), Some(&0.5));
    }

    #[test]
    fn the_selection_follows_the_program() {
        let mut st = state();
        st.selected = Some(812);
        st.update(sample(), None, None, None);
        assert_eq!(st.selected, Some(812));
        // It ended: nothing is selected any more.
        st.update(sample().into_iter().filter(|r| r.pid != 812).collect(), None, None, None);
        assert_eq!(st.selected, None);
    }

    #[test]
    fn end_process_spares_the_system() {
        let mut st = state();
        assert!(!st.can_end());
        st.selected = Some(1);
        assert!(!st.can_end());
        st.selected = Some(812);
        assert!(st.can_end());
        st.tab = 1;
        assert!(!st.can_end());
    }

    #[test]
    fn finds_what_was_clicked() {
        let mut st = state();
        let l = layout(W, H, &st);
        assert_eq!(hit(W, H, &st, l.tabs[1].x + 3, l.tabs[1].y + 3), Hit::Tab(1));
        assert_eq!(hit(W, H, &st, l.headers[2].x + 3, l.headers[2].y + 3), Hit::Header(2));
        // The second row holds Xorg.
        assert_eq!(hit(W, H, &st, l.rows.x + 5, l.rows.y + ROW_H + 2), Hit::Row(640));
        assert_eq!(hit(W, H, &st, l.rows.x + 5, l.rows.y + 10 * ROW_H), Hit::Nothing);
        assert_eq!(hit(W, H, &st, l.end_button.x + 3, l.end_button.y + 3), Hit::End);
        assert_eq!(hit(W, H, &st, l.scrollbar.up.x + 3, l.scrollbar.up.y + 3), Hit::ScrollUp);
        // The columns fill the list exactly, and nothing covers the buttons.
        assert_eq!(l.headers[NCOLS - 1].right(), l.rows.right());
        assert!(!l.end_button.overlaps(&l.list) && l.end_button.bottom() < l.status.y);
        st.tab = 1;
        assert_eq!(hit(W, H, &st, l.end_button.x + 3, l.end_button.y + 3), Hit::Nothing);
    }

    #[test]
    fn budget_dialog_modality_and_hits() {
        let mut st = state();
        st.selected = Some(812);
        assert!(st.can_budget());
        st.open_budget_dialog();
        assert!(st.budget_dialog.is_some());
        assert!(!st.can_budget());
        assert!(!st.can_end());

        let l = layout(W, H, &st);
        let ok = l.dialog_ok.unwrap();
        let cancel = l.dialog_cancel.unwrap();
        assert_eq!(hit(W, H, &st, ok.x + 2, ok.y + 2), Hit::BudgetOk);
        assert_eq!(hit(W, H, &st, cancel.x + 2, cancel.y + 2), Hit::BudgetCancel);
        // Clicks on underlying buttons are blocked while dialog is open:
        assert_eq!(hit(W, H, &st, l.end_button.x + 3, l.end_button.y + 3), Hit::Nothing);

        st.close_budget_dialog();
        assert!(st.budget_dialog.is_none());
        assert!(st.can_budget());
    }

    #[test]
    fn arrows_walk_the_list_and_scroll_it() {
        let mut st = State::default();
        st.update((0..100).map(|i| row(100 + i, "p", 0.0, 1000 - u64::from(i))).collect(), None, None, None);
        let visible = layout(W, H, &st).visible;
        st.step(true, W, H);
        assert_eq!(st.selected, Some(100));
        for _ in 0..visible {
            st.step(true, W, H);
        }
        assert_eq!(st.selected, Some(100 + visible as u32));
        assert_eq!(st.scroll, 1, "scrolled just enough to show it");
        st.scroll_by(1000, W, H);
        assert_eq!(st.scroll, 100 - visible);
        st.scroll_by(-1000, W, H);
        assert_eq!(st.scroll, 0);
    }

    #[test]
    fn draws_at_any_size() {
        let mut st = state();
        for (w, h) in [(W, H), (200, 120), (900, 700)] {
            for tab in [0, 1, 2, 3] {
                st.tab = tab;
                let mut s = Surface::new(w as usize, h as usize);
                draw(&mut s, w, h, &st);
            }
        }
        assert_eq!(group_digits(912_345), "912,345");
        assert_eq!(group_digits(7), "7");
        assert_eq!([812 << 10, 32_034_144, 6 << 30, 12 << 30].map(short), ["812M", "30.6G", "6144G", "12.0T"]);
        for kb in [9_999 << 10, 10_000 << 10, 99 << 20, 104_857_599, 9_999 << 20, 90 << 30] {
            assert!(short(kb).len() <= 5, "{} fits twice in the status bar", short(kb));
        }
    }

    #[test]
    fn context_menu_hits_and_actions() {
        let mut st = state();
        st.context_menu = Some(ContextMenu::for_process(50, 50, 812));
        assert_eq!(hit(W, H, &st, 60, 58), Hit::ContextMenuAction(ProcessAction::EndProcess));
        assert_eq!(hit(W, H, &st, 60, 88), Hit::ContextMenuAction(ProcessAction::Limits));
        assert_eq!(hit(W, H, &st, 60, 108), Hit::ContextMenuAction(ProcessAction::Unfreeze));
        assert_eq!(hit(W, H, &st, 60, 134), Hit::ContextMenuAction(ProcessAction::SetBudget));
        assert_eq!(hit(W, H, &st, 60, 154), Hit::ContextMenuAction(ProcessAction::RemoveBudget));
        assert_eq!(hit(W, H, &st, 400, 300), Hit::DismissMenu);
    }

    #[test]
    fn limits_of_the_whole_computer() {
        let mut st = state();
        st.tab = 3;
        st.computer = Computer { programs: vec![true; 8], desktop: vec![true; 8], load: None, speed: None };
        // The nth button called that: programs' cores come first.
        let press = |st: &State, label: &str, nth: usize| {
            let b = limit_buttons(layout(W, H, st).panel.inset(10), st);
            let r = b.iter().filter(|b| b.label == label).nth(nth).unwrap().rect;
            match hit(W, H, st, r.x + 3, r.y + 3) {
                Hit::Change(k) => change(W, H, st, k),
                _ => None,
            }
        };
        let only = |on: &[usize]| (0..8).map(|c| on.contains(&c)).collect::<Vec<_>>();
        assert_eq!(press(&st, "Apply", 0), None, "nothing chosen");
        // The desktop on core 7: none, then that one.
        for label in ["None", "7"] {
            let Some(Change::Choose(p, d)) = press(&st, label, 1) else { panic!("{label}") };
            st.chosen = Some((p, d));
            assert_eq!(press(&st, "Apply", 0).is_some(), label == "7", "a desktop without a core can't run");
        }
        // Programs without core 0.
        let Some(Change::Choose(p, d)) = press(&st, "0", 0) else { panic!() };
        st.chosen = Some((p, d));
        assert_eq!(press(&st, "Apply", 0), Some(Change::Computer(only(&[1, 2, 3, 4, 5, 6, 7]), only(&[7]))));
        assert_eq!(press(&st, "90%", 0), Some(Change::Load(Some(90))));
        assert_eq!(press(&st, "No turbo", 0), None, "not on this processor");
        st.computer.speed = Some(0);
        assert_eq!(press(&st, "No turbo", 0), Some(Change::Speed(1)));
    }

    #[test]
    fn limits_of_the_chosen_program() {
        let mut st = state();
        st.tab = 2;
        st.computer = Computer { programs: vec![true; 16], desktop: vec![true; 16], load: None, speed: None };
        let press = |st: &State, label: &str| {
            let l = limit_buttons(layout(W, H, st).panel.inset(10), st);
            let i = l.iter().position(|b| b.label == label).unwrap();
            let r = l[i].rect;
            match hit(W, H, st, r.x + 3, r.y + 3) {
                Hit::Change(k) => {
                    assert_eq!(k, i);
                    change(W, H, st, k)
                }
                _ => None,
            }
        };
        assert_eq!(press(&st, "High"), None, "nothing chosen");
        st.selected = Some(812);
        st.limits = Some(Limits { priority: 2, share: None, cores: vec![true; 16], ..Default::default() });
        assert_eq!(press(&st, "High"), Some(Change::Priority(812, 3)));
        assert_eq!(press(&st, "25%"), Some(Change::Share(812, Some(25))));
        assert_eq!(press(&st, "Unfreeze"), Some(Change::Unfreeze(812)));
        assert_eq!(press(&st, "4 cores"), Some(Change::KeepCores(812, 4)));
        st.mem = Some((4 << 20, 8 << 20));
        assert_eq!(press(&st, "4 GB"), Some(Change::KeepMemory(812, 4096)));
        assert_eq!(press(&st, "8 GB"), None, "all there is");
        let Some(Change::Cores(812, cores)) = press(&st, "3") else { panic!() };
        assert_eq!(cores.iter().filter(|&&c| c).count(), 15);
        assert!(!cores[3]);
        // The last core can't be taken away.
        st.limits.as_mut().unwrap().cores = (0..16).map(|c| c == 5).collect();
        assert_eq!(press(&st, "5"), None);
        assert_eq!(press(&st, "All"), Some(Change::Cores(812, vec![true; 16])));
        // Process 1 is the system.
        st.selected = Some(1);
        assert_eq!(press(&st, "High"), None);
        // Nothing overlaps, with as many cores as fit.
        st.selected = Some(812);
        for (tab, n) in [1, 16, 32, 64, 65, 128, 192, 1000, 1024, 4096, 8192].into_iter().flat_map(|n| [(2, n), (3, n)]) {
            st.tab = tab;
            st.computer = Computer { programs: vec![true; n], desktop: vec![true; n], ..Default::default() };
            st.limits = Some(Limits { priority: 2, share: None, cores: vec![true; n], ..Default::default() });
            let l = limit_buttons(layout(W, H, &st).panel.inset(10), &st);
            for (i, a) in l.iter().enumerate() {
                assert!(l[i + 1..].iter().all(|b| !a.rect.overlaps(&b.rect)), "{n} cores: {}", a.label);
                assert!(a.rect.right() <= W - 8 && a.rect.bottom() < H - 24);
                assert!(text_width(&a.label) <= a.rect.w - 2, "{n} cores: {} is too long", a.label);
            }
        }
    }

    #[test]
    fn a_thousand_cores() {
        let mut st = state();
        st.tab = 3;
        let n = 1024;
        st.computer = Computer { programs: vec![true; n], desktop: vec![true; n], ..Default::default() };
        let press = |st: &State, label: &str| {
            let r = limit_buttons(layout(W, H, st).panel.inset(10), st).into_iter().find(|b| b.label == label).unwrap().rect;
            let Hit::Change(i) = hit(W, H, st, r.x + 3, r.y + 3) else { panic!("{label}") };
            (change(W, H, st, i).unwrap(), page_at(W, H, st, r.x + 3, r.y + 3))
        };
        // Every core has a button, once.
        let shown = |n: usize, page: usize| core_grid(Rect::new(0, 0, 388, 84), n, page).iter().flat_map(|b| b.2..b.2 + b.3).collect::<Vec<_>>();
        for n in [65, 100, 1024, 8192] {
            st.computer.programs = vec![true; n];
            assert_eq!(shown(n, 0), (0..n).collect::<Vec<_>>());
            assert_eq!((1..=st.pages()).flat_map(|p| shown(n, p)).collect::<Vec<_>>(), (0..n).collect::<Vec<_>>());
        }
        st.computer.programs = vec![true; n];
        // The page number: typed, stepped, and back to 0.
        let typed = |st: &mut State, keys: &str| {
            keys.chars().for_each(|c| assert!(st.page_key(Key::Char(c))));
            st.page_key(Key::Enter);
            st.page
        };
        assert_eq!(st.pages(), 32);
        assert_eq!(typed(&mut st, "11"), 11);
        assert_eq!(press(&st, "<").0, Change::Open(10));
        assert_eq!(press(&st, ">").0, Change::Open(12));
        assert_eq!(typed(&mut st, "999"), 32, "past the last");
        let field = pager(layout(W, H, &st).panel.inset(10), &st).unwrap().field;
        assert_eq!(hit(W, H, &st, field.x + 2, field.y + 2), Hit::PageField);
        st.page_text = Some(String::new());
        assert!(st.page_key(Key::Char('e')), "doesn't end the program");
        assert!(st.page_key(Key::Escape) && st.page == 32 && !st.page_key(Key::Escape));
        assert_eq!(typed(&mut st, "0"), 0);
        // 32 at once off, then one of them on again by itself.
        let (Change::Choose(p, d), Some(page)) = press(&st, "992+") else { panic!() };
        assert_eq!((p.iter().filter(|&&c| c).count(), page), (992, 32));
        (st.chosen, st.page) = (Some((p, d)), page);
        let (Change::Choose(p, d), None) = press(&st, "1023") else { panic!() };
        assert!(p[1023] && !p[1022]);
        st.chosen = Some((p, d));
        assert_eq!(press(&st, "Back").0, Change::Open(0));
        st.page = 0;
        // Some of them on: a click puts them all on.
        let (Change::Choose(p, _), _) = press(&st, "992+") else { panic!() };
        assert!(!p.contains(&false));
    }

    fn card(name: &str, driver: &str, load: Option<f32>) -> Gpu {
        Gpu { name: name.into(), driver: driver.into(), load, temp: Some(54), ..Gpu::default() }
    }

    #[test]
    fn graphics_cards_in_performance() {
        let mut st = state();
        st.tab = 1;
        let p = layout(W, H, &st).panel.inset(10);
        assert_eq!(gpus_shown(p, &st), (0, 0));
        for n in [1, 2, 8] {
            st.update_gpus((0..n).map(|k| card("AMD Raphael", "amdgpu", Some(k as f32))).collect());
            for (w, h) in [(W, H), (200, 120), (320, 200), (900, 700), (3000, 2000)] {
                draw(&mut Surface::new(w as usize, h as usize), w, h, &st);
            }
        }
        // Two fit; the wheel and the arrows bring the others, and stop at the ends.
        assert_eq!(gpus_shown(p, &st), (0, 2));
        st.scroll_by(3, W, H);
        assert_eq!(gpus_shown(p, &st), (1, 2));
        for _ in 0..20 {
            st.step(true, W, H);
        }
        assert_eq!(gpus_shown(p, &st), (6, 2));
        for _ in 0..20 {
            st.scroll_by(-3, W, H);
        }
        assert_eq!(gpus_shown(p, &st), (0, 2));
        // The list of programs stayed where it was.
        assert_eq!(st.scroll, 0);
        assert_eq!(st.gpus[7].1.len(), 1);
    }

    #[test]
    fn says_what_a_card_can() {
        let g = Gpu { mem: Some((812 << 10, 6144 << 10)), ..card("", "nvidia", None) };
        assert_eq!(about_gpu(&g), ["812 of 6144 MB, 54 C"]);
        let g = Gpu { shared_kb: Some(300 << 10), ..g };
        assert_eq!(about_gpu(&g), ["812 of 6144 MB, 300 MB shared, 54 C"]);
        assert_eq!(about_gpu(&card("", "nouveau", None)).len(), 3);
        assert_eq!(about_gpu(&Gpu { asleep: true, ..g }), ["Switched off until something needs it."]);
        // Each line fits beside the meter.
        for g in [card("", "nouveau", None), Gpu { asleep: true, ..Gpu::default() }] {
            assert!(about_gpu(&g).iter().all(|l| text_width(l) + 6 <= W - 144), "{g:?}");
        }
    }

    /// Pictures of a huge computer: FERRO_PICTURES=folder cargo test pictures
    #[test]
    fn pictures() {
        let Some(dir) = std::env::var_os("FERRO_PICTURES").map(std::path::PathBuf::from) else { return };
        let mut st = state();
        let n = 1024;
        st.two_each = true;
        st.selected = Some(812);
        st.mem = Some((3 << 30, 6 << 30));
        st.cpu = Some(37.0);
        let programs: Vec<bool> = (0..n).map(|c| c < 992 && !(300..330).contains(&c)).collect();
        st.computer = Computer { desktop: programs.iter().map(|c| !c).collect(), programs, load: Some(90), speed: Some(0) };
        st.limits = Some(Limits { priority: 2, share: None, cores: (0..n).map(|c| c < 520).collect(), ..Default::default() });
        let nvidia = Gpu { mem: Some((812 << 10, 6144 << 10)), ..card("NVIDIA GeForce GTX 1660", "nvidia", Some(0.0)) };
        let amd = Gpu { mem: Some((310 << 10, 512 << 10)), shared_kb: Some(420 << 10), ..card("AMD Raphael", "amdgpu", Some(0.0)) };
        let old = card("NVIDIA GeForce GTX 1660", "nouveau", None);
        let views =
            [("whole-pc", 3, 0), ("one-page", 3, 11), ("one-program", 2, 0), ("gpu-0", 1, 0), ("gpu-1", 1, 1), ("gpu-2", 1, 2), ("gpu-8", 1, 8)];
        for (name, tab, page) in views {
            (st.tab, st.page) = (tab, page);
            if tab == 1 {
                st.gpus.clear();
                for k in 0..60 {
                    let load = |by: f32| Some(50.0 + 45.0 * (k as f32 / by).sin());
                    st.update(sample(), load(5.0), Some(((2 << 20) + k * 9_000, 6 << 20)), Some(3725));
                    let first = if page == 2 { old.clone() } else { Gpu { load: load(9.0), ..nvidia.clone() } };
                    st.update_gpus(
                        (0..page).map(|n| if n == 0 { first.clone() } else { Gpu { load: load(3.0 + n as f32), ..amd.clone() } }).collect(),
                    );
                }
            }
            let mut s = Surface::new(W as usize, H as usize);
            draw(&mut s, W, H, &st);
            let mut ppm = format!("P6 {W} {H} 255\n").into_bytes();
            ppm.extend(s.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(dir.join(format!("{name}.ppm")), ppm).unwrap();
        }
    }

    #[test]
    fn performance_tab_and_dialogs_never_hit_rows() {
        let mut st = state();
        // On Processes tab, hitting row 0 returns its PID.
        assert_eq!(hit_row(W, H, &st, 20, 60), Some(812));

        // On Performance tab, hit_row must return None.
        st.tab = 1;
        assert_eq!(hit_row(W, H, &st, 20, 60), None);

        // When budget dialog is open, hit_row must also return None.
        st.tab = 0;
        st.selected = Some(812);
        st.open_budget_dialog();
        assert!(st.budget_dialog.is_some());
        assert_eq!(hit_row(W, H, &st, 20, 60), None);
    }

    #[test]
    fn test_tree_view_nesting() {
        let mut r1 = row(1, "systemd", 0.0, 1000);
        r1.ppid = 0;
        let mut r2 = row(100, "ferro-wm", 1.0, 5000);
        r2.ppid = 1;
        let mut r3 = row(101, "ferro-files", 2.0, 8000);
        r3.ppid = 100;
        let mut r4 = row(102, "geany", 0.5, 4000);
        r4.ppid = 100;

        let mut st = State { tree_view: true, ..State::default() };
        st.update(vec![r1, r2, r3, r4], None, None, None);

        assert_eq!(st.rows.len(), 4);
        assert_eq!(st.rows[0].name, "ferro-wm");
        assert!(st.rows[1].name == "ferro-files" || st.rows[1].name == "geany");
        assert!(st.rows[1].prefix.contains("├─") || st.rows[1].prefix.contains("└─"));
        assert!(st.rows[2].name == "ferro-files" || st.rows[2].name == "geany");
        assert!(st.rows[2].prefix.contains("├─") || st.rows[2].prefix.contains("└─"));
        assert_eq!(st.rows[3].name, "systemd");
    }
}
