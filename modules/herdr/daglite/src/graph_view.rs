use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::process::Command;

use unicode_width::UnicodeWidthChar;

use crate::{ingest, view};
use daglite_core::cli::today;
use daglite_core::event::{Body, By};
use daglite_core::fold::{IssueState, State, word};
use daglite_core::store::Store;

const CARD_W: usize = 18;
const CARD_H: usize = 4;
const GAP_X: usize = 4;
const GAP_Y: usize = 3;

#[derive(Debug, Clone)]
pub struct GraphNode {
    pub id: String,
    pub title: String,
    pub state: IssueState,
    pub priority_label: String,
    pub badge: String,
    pub acked: bool,
    pub x: usize,
    pub y: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone)]
pub struct GraphLayout {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub canvas_w: usize,
    pub canvas_h: usize,
    pub hidden_done: usize,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OffscreenCounts {
    pub left_human: usize,
    pub left_run: usize,
    pub right_human: usize,
    pub right_run: usize,
    pub up_human: usize,
    pub up_run: usize,
    pub down_human: usize,
    pub down_run: usize,
}

#[derive(Debug, Clone)]
pub struct ViewState {
    pub selected: Option<String>,
    pub cam_x: usize,
    pub cam_y: usize,
    pub active_only: bool,
    pub collapse_done: bool,
    pub detail_open: bool,
    pub status_msg: Option<String>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            selected: None,
            cam_x: 0,
            cam_y: 0,
            active_only: false,
            collapse_done: true,
            detail_open: false,
            status_msg: None,
        }
    }
}

fn state_icon(state: IssueState) -> char {
    match state {
        IssueState::WaitingHuman => '!',
        IssueState::InProgress => '*',
        IssueState::Review => 'R',
        IssueState::Todo => '○',
        IssueState::Done => '✓',
        IssueState::Stale => '?',
    }
}

fn pad_or_trim(text: &str, max_width: usize) -> String {
    let mut out = String::new();
    let mut w = 0;
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let total: usize = chars.iter().map(|c| c.width().unwrap_or(0)).sum();
    if total <= max_width {
        out.extend(chars);
        out.push_str(&" ".repeat(max_width - total));
        return out;
    }
    let limit = max_width.saturating_sub(1);
    for c in chars {
        let cw = c.width().unwrap_or(0);
        if w + cw > limit {
            break;
        }
        out.push(c);
        w += cw;
    }
    if max_width > 0 {
        out.push('…');
        w += 1;
    }
    if w < max_width {
        out.push_str(&" ".repeat(max_width - w));
    }
    out
}

pub fn build_layout(state: &State, active_only: bool, collapse_done: bool) -> GraphLayout {
    let mut visible_ids: Vec<String> = Vec::new();
    let mut hidden_done = 0usize;
    for id in state.issues.keys() {
        let st = state.issue_state(id);
        if (active_only || collapse_done) && st == IssueState::Done {
            hidden_done += 1;
            continue;
        }
        visible_ids.push(id.clone());
    }
    let visible_set: BTreeSet<&str> = visible_ids.iter().map(String::as_str).collect();

    // Collect DAG edges: parent -> child and blocked_by -> issue
    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut parents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for id in &visible_ids {
        let issue = &state.issues[id];
        if let Some(p) = issue.parent.as_deref()
            && visible_set.contains(p)
        {
            edges.push(GraphEdge {
                from: p.into(),
                to: id.clone(),
            });
            parents.entry(id.as_str()).or_default().push(p);
        }
        for b in &issue.blocked_by {
            if visible_set.contains(b.as_str()) {
                let edge = GraphEdge {
                    from: b.clone(),
                    to: id.clone(),
                };
                if !edges.contains(&edge) {
                    edges.push(edge);
                    parents.entry(id.as_str()).or_default().push(b.as_str());
                }
            }
        }
    }

    // Compute longest-path layer (with cycle guard)
    let mut layers: BTreeMap<&str, usize> = BTreeMap::new();
    fn depth_of<'a>(
        id: &'a str,
        parents: &BTreeMap<&'a str, Vec<&'a str>>,
        memo: &mut BTreeMap<&'a str, usize>,
        visiting: &mut BTreeSet<&'a str>,
    ) -> usize {
        if let Some(&d) = memo.get(id) {
            return d;
        }
        if !visiting.insert(id) {
            return 0;
        }
        let d = parents
            .get(id)
            .map(|ps| {
                ps.iter()
                    .map(|p| depth_of(p, parents, memo, visiting) + 1)
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0);
        visiting.remove(id);
        memo.insert(id, d);
        d
    }
    let mut visiting = BTreeSet::new();
    for id in &visible_ids {
        depth_of(id.as_str(), &parents, &mut layers, &mut visiting);
    }

    // Group by layer and sort within each layer (WaitingHuman first, then priority, then id)
    let mut by_layer: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for id in &visible_ids {
        let l = *layers.get(id.as_str()).unwrap_or(&0);
        by_layer.entry(l).or_default().push(id.as_str());
    }
    for list in by_layer.values_mut() {
        list.sort_by_key(|id| {
            let st = state.issue_state(id);
            let human_rank = u8::from(st != IssueState::WaitingHuman);
            let prio = state.issues[*id].priority as u8;
            (human_rank, prio, *id)
        });
    }

    let max_cols = by_layer.values().map(Vec::len).max().unwrap_or(0);
    let total_w = if max_cols == 0 {
        CARD_W
    } else {
        max_cols * CARD_W + (max_cols - 1) * GAP_X + 2
    };
    let num_layers = by_layer.len();
    let total_h = if num_layers == 0 {
        CARD_H
    } else {
        num_layers * CARD_H + (num_layers - 1) * GAP_Y + 2
    };

    let mut nodes = Vec::new();
    for (layer_idx, (_, ids)) in by_layer.into_iter().enumerate() {
        let row_w = ids.len() * CARD_W + ids.len().saturating_sub(1) * GAP_X;
        let offset_x = (total_w.saturating_sub(row_w)) / 2;
        let y = 1 + layer_idx * (CARD_H + GAP_Y);
        for (col, id) in ids.into_iter().enumerate() {
            let issue = &state.issues[id];
            let st = state.issue_state(id);
            let badge = if st == IssueState::WaitingHuman {
                "HUMAN".into()
            } else if let Some(a) = &issue.assignee {
                a.harness.clone()
            } else if let Some((d, t)) = state.progress(id) {
                format!("{d}/{t}")
            } else {
                word(st)
            };
            nodes.push(GraphNode {
                id: id.into(),
                title: issue.title.clone(),
                state: st,
                priority_label: word(issue.priority),
                badge,
                acked: issue.acked,
                x: offset_x + col * (CARD_W + GAP_X),
                y,
            });
        }
    }

    GraphLayout {
        nodes,
        edges,
        canvas_w: total_w,
        canvas_h: total_h,
        hidden_done,
    }
}

struct Grid {
    w: usize,
    h: usize,
    cells: Vec<Vec<char>>,
}

impl Grid {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            cells: vec![vec![' '; w]; h],
        }
    }

    fn set(&mut self, x: usize, y: usize, ch: char) {
        if x < self.w && y < self.h {
            self.cells[y][x] = ch;
        }
    }

    fn write_str(&mut self, x: usize, y: usize, text: &str) {
        if y >= self.h {
            return;
        }
        let mut cx = x;
        for ch in text.chars() {
            let cw = ch.width().unwrap_or(1);
            if cw == 0 {
                continue;
            }
            if cx + cw > self.w {
                break;
            }
            self.cells[y][cx] = ch;
            if cw == 2 && cx + 1 < self.w {
                // Sentinel for second half of a wide CJK glyph
                self.cells[y][cx + 1] = '\0';
            }
            cx += cw;
        }
    }

    fn draw_vline(&mut self, x: usize, y0: usize, y1: usize) {
        let (a, b) = if y0 <= y1 { (y0, y1) } else { (y1, y0) };
        for y in a..=b {
            if x < self.w && y < self.h {
                let cur = self.cells[y][x];
                let next = match cur {
                    ' ' | '│' => '│',
                    '─' => '┼',
                    '┌' | '┐' | '┬' => '┬',
                    '└' | '┘' | '┴' => '┴',
                    other => other,
                };
                self.cells[y][x] = next;
            }
        }
    }

    fn draw_hline(&mut self, y: usize, x0: usize, x1: usize) {
        let (a, b) = if x0 <= x1 { (x0, x1) } else { (x1, x0) };
        for x in a..=b {
            if x < self.w && y < self.h {
                let cur = self.cells[y][x];
                let next = match cur {
                    ' ' | '─' => '─',
                    '│' => '┼',
                    other => other,
                };
                self.cells[y][x] = next;
            }
        }
    }
}

fn render_canvas(layout: &GraphLayout, selected: Option<&str>) -> Grid {
    let mut grid = Grid::new(layout.canvas_w, layout.canvas_h);
    let by_id: BTreeMap<&str, &GraphNode> =
        layout.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // Draw edges first so node boxes stay crisp on top
    for edge in &layout.edges {
        let (Some(from), Some(to)) = (by_id.get(edge.from.as_str()), by_id.get(edge.to.as_str()))
        else {
            continue;
        };
        let fx = from.x + CARD_W / 2;
        let fy = from.y + CARD_H;
        let tx = to.x + CARD_W / 2;
        let ty = to.y;
        if ty > fy {
            let mid_y = fy + (ty - fy) / 2;
            grid.draw_vline(fx, fy, mid_y);
            grid.draw_hline(mid_y, fx, tx);
            grid.draw_vline(tx, mid_y, ty.saturating_sub(1));
            grid.set(tx, ty.saturating_sub(1), '▼');
        }
    }

    // Draw node cards
    for node in &layout.nodes {
        let is_sel = selected == Some(node.id.as_str());
        let (tl, tr, bl, br, h, v) = if is_sel {
            ('┏', '┓', '┗', '┛', '━', '┃')
        } else {
            ('┌', '┐', '└', '┘', '─', '│')
        };
        let inner_w = CARD_W - 2;
        let top = format!("{tl}{}{tr}", h.to_string().repeat(inner_w));
        let bot = format!("{bl}{}{br}", h.to_string().repeat(inner_w));
        let line1_text = format!(" {} {}", state_icon(node.state), node.title);
        let line1 = format!("{v}{}{v}", pad_or_trim(&line1_text, inner_w));
        let line2_text = format!(" {} ({})", node.badge, node.priority_label);
        let line2 = format!("{v}{}{v}", pad_or_trim(&line2_text, inner_w));
        grid.write_str(node.x, node.y, &top);
        grid.write_str(node.x, node.y + 1, &line1);
        grid.write_str(node.x, node.y + 2, &line2);
        grid.write_str(node.x, node.y + 3, &bot);
    }

    grid
}

pub fn ensure_camera_follows(
    layout: &GraphLayout,
    view_state: &mut ViewState,
    vp_w: usize,
    vp_h: usize,
) {
    let Some(sel) = view_state.selected.as_deref() else {
        return;
    };
    let Some(node) = layout.nodes.iter().find(|n| n.id == sel) else {
        return;
    };
    // Keep selected card comfortably centered when panning
    let target_x = (node.x + CARD_W / 2).saturating_sub(vp_w / 2);
    let max_x = layout.canvas_w.saturating_sub(vp_w);
    view_state.cam_x = target_x.min(max_x);

    let target_y = (node.y + CARD_H / 2).saturating_sub(vp_h / 2);
    let max_y = layout.canvas_h.saturating_sub(vp_h);
    view_state.cam_y = target_y.min(max_y);
}

pub fn offscreen_counts(
    layout: &GraphLayout,
    cam_x: usize,
    cam_y: usize,
    vp_w: usize,
    vp_h: usize,
) -> OffscreenCounts {
    let mut c = OffscreenCounts::default();
    for node in &layout.nodes {
        let is_human = node.state == IssueState::WaitingHuman && !node.acked;
        let is_run = node.state == IssueState::InProgress;
        if !is_human && !is_run {
            continue;
        }
        let right = node.x + CARD_W;
        let bottom = node.y + CARD_H;
        if node.x < cam_x {
            if is_human {
                c.left_human += 1;
            } else {
                c.left_run += 1;
            }
        } else if right > cam_x + vp_w {
            if is_human {
                c.right_human += 1;
            } else {
                c.right_run += 1;
            }
        }
        if node.y < cam_y {
            if is_human {
                c.up_human += 1;
            } else {
                c.up_run += 1;
            }
        } else if bottom > cam_y + vp_h {
            if is_human {
                c.down_human += 1;
            } else {
                c.down_run += 1;
            }
        }
    }
    c
}

fn move_focus(layout: &GraphLayout, current: Option<&str>, dx: isize, dy: isize) -> Option<String> {
    if layout.nodes.is_empty() {
        return None;
    }
    let Some(cur_id) = current else {
        return Some(layout.nodes[0].id.clone());
    };
    let Some(cur) = layout.nodes.iter().find(|n| n.id == cur_id) else {
        return Some(layout.nodes[0].id.clone());
    };
    let cx = (cur.x + CARD_W / 2) as isize;
    let cy = (cur.y + CARD_H / 2) as isize;
    let mut best: Option<(isize, &GraphNode)> = None;
    for cand in &layout.nodes {
        if cand.id == cur.id {
            continue;
        }
        let tx = (cand.x + CARD_W / 2) as isize - cx;
        let ty = (cand.y + CARD_H / 2) as isize - cy;
        let valid = if dx < 0 {
            tx < 0
        } else if dx > 0 {
            tx > 0
        } else if dy < 0 {
            ty < 0
        } else {
            ty > 0
        };
        if !valid {
            continue;
        }
        // Prefer aligned candidates along the primary movement axis
        let primary = if dx != 0 { tx.abs() } else { ty.abs() };
        let secondary = if dx != 0 { ty.abs() } else { tx.abs() };
        let score = primary + secondary * 3;
        if best.is_none_or(|(b, _)| score < b) {
            best = Some((score, cand));
        }
    }
    best.map(|(_, n)| n.id.clone())
        .or_else(|| Some(cur.id.clone()))
}

fn next_human(layout: &GraphLayout, current: Option<&str>) -> Option<String> {
    let humans: Vec<&str> = layout
        .nodes
        .iter()
        .filter(|n| n.state == IssueState::WaitingHuman && !n.acked)
        .map(|n| n.id.as_str())
        .collect();
    if humans.is_empty() {
        return current.map(Into::into);
    }
    let idx = current
        .and_then(|c| humans.iter().position(|h| *h == c))
        .map(|i| (i + 1) % humans.len())
        .unwrap_or(0);
    Some(humans[idx].into())
}

pub fn render_frame(
    state: &State,
    view_state: &mut ViewState,
    term_w: usize,
    term_h: usize,
) -> String {
    let w = term_w.max(36);
    let h = term_h.max(12);
    let layout = build_layout(state, view_state.active_only, view_state.collapse_done);

    if view_state
        .selected
        .as_deref()
        .is_none_or(|s| !layout.nodes.iter().any(|n| n.id == s))
    {
        view_state.selected = layout
            .nodes
            .iter()
            .find(|n| n.state == IssueState::WaitingHuman && !n.acked)
            .or_else(|| layout.nodes.first())
            .map(|n| n.id.clone());
    }

    if view_state.detail_open {
        let mut out = String::new();
        out.push_str(&pad_or_trim(
            " [DETAIL] Enter/Esc: back  f: jump  y: ack",
            w,
        ));
        out.push('\n');
        out.push_str(&"=".repeat(w));
        out.push('\n');
        let nodes = state.nodes(today());
        let body = view_state
            .selected
            .as_deref()
            .map(|id| view::preview(state, &nodes, id))
            .unwrap_or_else(|| "No issue selected.".into());
        for line in body.lines().take(h.saturating_sub(3)) {
            out.push_str(&pad_or_trim(line, w));
            out.push('\n');
        }
        return out;
    }

    // Header (2 lines) + Footer (4 lines) = 6 lines reserved
    let vp_h = h.saturating_sub(6).max(4);
    let vp_w = w;
    ensure_camera_follows(&layout, view_state, vp_w, vp_h);
    let off = offscreen_counts(&layout, view_state.cam_x, view_state.cam_y, vp_w, vp_h);

    let human_cnt = layout
        .nodes
        .iter()
        .filter(|n| n.state == IssueState::WaitingHuman && !n.acked)
        .count();
    let run_cnt = layout
        .nodes
        .iter()
        .filter(|n| n.state == IssueState::InProgress)
        .count();

    let mut off_tags = Vec::new();
    if off.left_human > 0 || off.left_run > 0 {
        off_tags.push(format!("◀!{}*{}", off.left_human, off.left_run));
    }
    if off.right_human > 0 || off.right_run > 0 {
        off_tags.push(format!("▶!{}*{}", off.right_human, off.right_run));
    }
    if off.up_human > 0 || off.up_run > 0 {
        off_tags.push(format!("▲!{}*{}", off.up_human, off.up_run));
    }
    if off.down_human > 0 || off.down_run > 0 {
        off_tags.push(format!("▼!{}*{}", off.down_human, off.down_run));
    }

    let header = format!(
        "[!]Human:{human_cnt} [*]Run:{run_cnt} [✓]Hid:{} {}",
        layout.hidden_done,
        off_tags.join(" ")
    );

    let mut out = String::new();
    out.push_str(&pad_or_trim(&header, w));
    out.push('\n');
    out.push_str(&"=".repeat(w));
    out.push('\n');

    if layout.nodes.is_empty() {
        out.push_str(&pad_or_trim(
            " (no issues to display; press c to toggle done)",
            w,
        ));
        out.push('\n');
        for _ in 1..vp_h {
            out.push_str(&" ".repeat(w));
            out.push('\n');
        }
    } else {
        let grid = render_canvas(&layout, view_state.selected.as_deref());
        for vy in 0..vp_h {
            let gy = view_state.cam_y + vy;
            let mut row = String::new();
            let mut col_used = 0;
            if gy < grid.h {
                let mut gx = view_state.cam_x;
                while col_used < vp_w && gx < grid.w {
                    let ch = grid.cells[gy][gx];
                    if ch == '\0' {
                        // Left edge clipped the second half of a wide char
                        row.push(' ');
                        col_used += 1;
                        gx += 1;
                        continue;
                    }
                    let cw = ch.width().unwrap_or(1);
                    if col_used + cw > vp_w {
                        row.push(' ');
                        col_used += 1;
                        break;
                    }
                    row.push(ch);
                    col_used += cw;
                    gx += cw;
                }
            }
            if col_used < vp_w {
                row.push_str(&" ".repeat(vp_w - col_used));
            }
            out.push_str(&row);
            out.push('\n');
        }
    }

    out.push_str(&"-".repeat(w));
    out.push('\n');

    // Bottom inspector (2 lines) + keybar (1 line)
    if let Some(sel_id) = view_state.selected.as_deref()
        && let Some(issue) = state.issues.get(sel_id)
    {
        let st = word(state.issue_state(sel_id));
        let title_line = format!("[{st}/{}] {}", word(issue.priority), issue.title);
        let detail = issue
            .description
            .as_deref()
            .or_else(|| {
                state
                    .asks
                    .values()
                    .find(|a| a.issue == sel_id && a.answer.is_none())
                    .map(|a| a.ask.as_str())
            })
            .unwrap_or("Enter for details");
        out.push_str(&pad_or_trim(&title_line, w));
        out.push('\n');
        out.push_str(&pad_or_trim(
            view_state.status_msg.as_deref().unwrap_or(detail),
            w,
        ));
        out.push('\n');
    } else {
        out.push_str(&pad_or_trim("No selection", w));
        out.push('\n');
        out.push_str(&pad_or_trim(
            view_state.status_msg.as_deref().unwrap_or(""),
            w,
        ));
        out.push('\n');
    }

    let keys = "[hjkl]Move [n]Human [Enter]Info [f]Jump [y]Ack [c]Done [q]Quit";
    out.push_str(&pad_or_trim(keys, w));
    out
}

fn terminal_size() -> (usize, usize) {
    if let Ok(output) = Command::new("stty")
        .args(["-f", "/dev/tty", "size"])
        .output()
        && output.status.success()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        let parts: Vec<&str> = text.split_whitespace().collect();
        if parts.len() == 2
            && let (Ok(rows), Ok(cols)) = (parts[0].parse::<usize>(), parts[1].parse::<usize>())
        {
            return (cols, rows);
        }
    }
    let cols = env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(80);
    let rows = env::var("LINES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(24);
    (cols, rows)
}

struct RawModeGuard {
    saved: Option<String>,
}

impl RawModeGuard {
    fn enter() -> Self {
        let saved = Command::new("stty")
            .args(["-f", "/dev/tty", "-g"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        let _ = Command::new("stty")
            .args(["-f", "/dev/tty", "raw", "-echo"])
            .status();
        Self { saved }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if let Some(saved) = &self.saved {
            let _ = Command::new("stty")
                .args(["-f", "/dev/tty", saved])
                .status();
        } else {
            let _ = Command::new("stty")
                .args(["-f", "/dev/tty", "sane"])
                .status();
        }
    }
}

pub fn render_once(
    store: &Store,
    width: usize,
    height: usize,
    collapse_done: bool,
) -> Result<(), String> {
    let state = State::fold(&store.events()?)?;
    let mut vs = ViewState {
        collapse_done,
        ..ViewState::default()
    };
    println!("{}", render_frame(&state, &mut vs, width, height));
    Ok(())
}

pub fn run_interactive(store: &mut Store) -> Result<(), String> {
    let mut tty_in = OpenOptions::new()
        .read(true)
        .open("/dev/tty")
        .map_err(|e| format!("open /dev/tty: {e}"))?;
    let mut out = io::stdout();
    let _raw = RawModeGuard::enter();
    let _ = write!(out, "\x1b[?1049h\x1b[?25l");
    let _ = out.flush();

    let mut vs = ViewState::default();
    let mut jump_target: Option<String> = None;

    let result = loop {
        let state = match store.events().and_then(|ev| State::fold(&ev)) {
            Ok(s) => s,
            Err(e) => break Err(e),
        };
        let (w, h) = terminal_size();
        let frame = render_frame(&state, &mut vs, w, h);
        let _ = write!(out, "\x1b[H\x1b[2J{}", frame.replace('\n', "\r\n"));
        let _ = out.flush();

        let mut buf = [0u8; 3];
        let n = match tty_in.read(&mut buf[..1]) {
            Ok(0) => break Ok(()),
            Ok(n) => n,
            Err(e) => break Err(format!("read key: {e}")),
        };
        vs.status_msg = None;
        let key = if buf[0] == 0x1b && n == 1 {
            // Check for arrow escape sequence
            let _ = tty_in.read(&mut buf[1..3]);
            match &buf {
                b"\x1b[A" => 'k',
                b"\x1b[B" => 'j',
                b"\x1b[C" => 'l',
                b"\x1b[D" => 'h',
                _ => '\x1b',
            }
        } else {
            buf[0] as char
        };

        let layout = build_layout(&state, vs.active_only, vs.collapse_done);
        match key {
            'q' | '\x03' => break Ok(()),
            '\x1b' => {
                if vs.detail_open {
                    vs.detail_open = false;
                } else {
                    break Ok(());
                }
            }
            '\r' | '\n' => vs.detail_open = !vs.detail_open,
            'h' => vs.selected = move_focus(&layout, vs.selected.as_deref(), -1, 0),
            'l' => vs.selected = move_focus(&layout, vs.selected.as_deref(), 1, 0),
            'k' => vs.selected = move_focus(&layout, vs.selected.as_deref(), 0, -1),
            'j' => vs.selected = move_focus(&layout, vs.selected.as_deref(), 0, 1),
            'n' => vs.selected = next_human(&layout, vs.selected.as_deref()),
            'a' => vs.active_only = !vs.active_only,
            'c' => vs.collapse_done = !vs.collapse_done,
            'r' => {
                vs.status_msg = match ingest::reconcile(store, None) {
                    Ok(()) => Some("Reconciled.".into()),
                    Err(e) => Some(format!("Reconcile error: {e}")),
                };
            }
            'y' => {
                if let Some(id) = vs.selected.clone() {
                    vs.status_msg = match store.append(By::Human, Body::Acked { issue: id }) {
                        Ok(_) => Some("Acked.".into()),
                        Err(e) => Some(format!("Ack error: {e}")),
                    };
                }
            }
            'f' => {
                if let Some(id) = vs.selected.clone() {
                    jump_target = Some(id);
                    break Ok(());
                }
            }
            _ => {}
        }
    };

    let _ = write!(out, "\x1b[?25h\x1b[?1049l");
    let _ = out.flush();
    drop(_raw);

    result?;
    if let Some(issue) = jump_target {
        view::jump(store, &issue)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use daglite_core::event::{Criterion, Event, IssueFields, Priority, Requester};
    use unicode_width::UnicodeWidthStr;

    fn sample_state() -> State {
        let mk = |id: &str, title: &str, prio: Priority, blocked_by: Vec<&str>| Event {
            id: id.into(),
            ts: id.into(),
            by: By::Human,
            body: Body::IssueCreated {
                requested_by: Requester::Human,
                completion_criteria: vec![Criterion {
                    text: "done".into(),
                    check: None,
                    human: false,
                }],
                fields: IssueFields {
                    title: Some(title.into()),
                    priority: Some(prio),
                    blocked_by: (!blocked_by.is_empty())
                        .then(|| blocked_by.into_iter().map(Into::into).collect()),
                    ..IssueFields::default()
                },
            },
        };
        let events = vec![
            mk("i1", "要件整理", Priority::P1, vec![]),
            mk("i2", "認証方式選定", Priority::P0, vec!["i1"]),
            mk("i3", "DBスキーマ", Priority::P1, vec!["i1"]),
            mk("i4", "キャッシュ設計", Priority::P2, vec!["i1"]),
            mk("i5", "E2Eテスト", Priority::P1, vec!["i2", "i3", "i4"]),
            Event {
                id: "e_ask".into(),
                ts: "e_ask".into(),
                by: By::Agent,
                body: Body::AskOpened {
                    issue: "i2".into(),
                    ask: "JWT or Session?".into(),
                },
            },
        ];
        State::fold(&events).unwrap()
    }

    #[test]
    fn builds_layered_2d_layout_and_tracks_offscreen_human_nodes_on_mobile_width() {
        let state = sample_state();
        let layout = build_layout(&state, false, false);
        assert_eq!(layout.nodes.len(), 5);
        assert_eq!(layout.edges.len(), 6);
        let y1 = layout.nodes.iter().find(|n| n.id == "i1").unwrap().y;
        let y2 = layout.nodes.iter().find(|n| n.id == "i2").unwrap().y;
        let y5 = layout.nodes.iter().find(|n| n.id == "i5").unwrap().y;
        assert!(
            y1 < y2 && y2 < y5,
            "expected layered y order: {y1}, {y2}, {y5}"
        );

        // On mobile width (50 cols), 3 parallel nodes (i2, i3, i4) exceed viewport width
        assert!(layout.canvas_w > 50);
        let mut vs = ViewState {
            selected: Some("i4".into()),
            collapse_done: false,
            ..ViewState::default()
        };
        let frame = render_frame(&state, &mut vs, 50, 22);
        // Camera panned right to i4, so i2 (WaitingHuman on the left) shows as offscreen left
        assert!(frame.contains("◀!1"), "{frame}");
        assert!(frame.contains("キャッシュ設計"), "{frame}");
        // Every line fits within 50 display columns
        for line in frame.lines() {
            assert!(
                line.width() <= 50,
                "line width {} > 50: {line:?}",
                line.width()
            );
        }
    }

    #[test]
    fn next_human_jumps_and_camera_follows_to_keep_card_visible() {
        let state = sample_state();
        let layout = build_layout(&state, false, false);
        let mut vs = ViewState {
            selected: Some("i4".into()),
            collapse_done: false,
            ..ViewState::default()
        };
        vs.selected = next_human(&layout, vs.selected.as_deref());
        assert_eq!(vs.selected.as_deref(), Some("i2"));
        ensure_camera_follows(&layout, &mut vs, 50, 16);
        let off = offscreen_counts(&layout, vs.cam_x, vs.cam_y, 50, 16);
        assert_eq!(off.left_human + off.right_human, 0);
    }
}
