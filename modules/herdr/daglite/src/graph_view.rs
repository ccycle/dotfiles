use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::process::{Command, Stdio};

use unicode_width::UnicodeWidthChar;

use crate::{ingest, view};
use daglite_core::event::{
    AgentRef, AgentStatus, Body, By, Criterion, Event, IssueFields, PrState, Priority, Requester,
    Verdict,
};
use daglite_core::fold::{IssueState, State, word};
use daglite_core::store::Store;

const CARD_H: usize = 4;
const GAP_X: usize = 4;
const GAP_Y: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Style {
    #[default]
    Plain,
    Edge,
    Selected,
    Human,
    Running,
    Review,
    Done,
}

impl Style {
    fn ansi(self) -> &'static str {
        match self {
            Style::Plain => "",
            Style::Edge | Style::Done => "\x1b[90m",
            Style::Selected => "\x1b[1;96m",
            Style::Human => "\x1b[1;33m",
            Style::Running => "\x1b[36m",
            Style::Review => "\x1b[35m",
        }
    }
}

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
    pub card_w: usize,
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
    pub detail_scroll: usize,
    pub color: bool,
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
            detail_scroll: 0,
            color: true,
            status_msg: None,
        }
    }
}

fn card_width_for(term_w: usize) -> usize {
    if term_w < 64 {
        22
    } else if term_w < 100 {
        24
    } else {
        26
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

fn state_style(state: IssueState, selected: bool) -> Style {
    if selected {
        return Style::Selected;
    }
    match state {
        IssueState::WaitingHuman => Style::Human,
        IssueState::InProgress => Style::Running,
        IssueState::Review => Style::Review,
        IssueState::Done => Style::Done,
        IssueState::Todo | IssueState::Stale => Style::Plain,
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

pub fn build_layout(
    state: &State,
    active_only: bool,
    collapse_done: bool,
    card_w: usize,
) -> GraphLayout {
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

    let mut by_layer: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for id in &visible_ids {
        let l = *layers.get(id.as_str()).unwrap_or(&0);
        by_layer.entry(l).or_default().push(id.as_str());
    }
    fn rank_key<'a>(state: &State, id: &'a str) -> (u8, u8, &'a str) {
        let human_rank = u8::from(state.issue_state(id) != IssueState::WaitingHuman);
        (human_rank, state.issues[id].priority as u8, id)
    }
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut roots: Vec<&str> = Vec::new();
    for id in &visible_ids {
        let layer = layers[id.as_str()];
        let tree_parent = state.issues[id]
            .parent
            .as_deref()
            .filter(|p| visible_set.contains(p))
            .or_else(|| {
                parents
                    .get(id.as_str())
                    .into_iter()
                    .flatten()
                    .copied()
                    .find(|b| layers[b] + 1 == layer)
            });
        match tree_parent {
            Some(p) => children.entry(p).or_default().push(id.as_str()),
            None => roots.push(id.as_str()),
        }
    }
    for list in children.values_mut() {
        list.sort_by_key(|id| rank_key(state, id));
    }
    roots.sort_by_key(|id| rank_key(state, id));

    fn place_subtree<'a>(
        id: &'a str,
        children: &BTreeMap<&'a str, Vec<&'a str>>,
        x_of: &mut BTreeMap<&'a str, usize>,
        slots: &mut usize,
        slot_w: usize,
    ) {
        x_of.insert(id, usize::MAX);
        let mut child_xs = Vec::new();
        for &c in children.get(id).into_iter().flatten() {
            if !x_of.contains_key(c) {
                place_subtree(c, children, x_of, slots, slot_w);
                child_xs.push(x_of[c]);
            }
        }
        let x = match (child_xs.first(), child_xs.last()) {
            (Some(lo), Some(hi)) => (lo + hi) / 2,
            _ => {
                *slots += 1;
                1 + (*slots - 1) * slot_w
            }
        };
        x_of.insert(id, x);
    }
    let mut x_of: BTreeMap<&str, usize> = BTreeMap::new();
    let mut slots = 0usize;
    for &r in &roots {
        place_subtree(r, &children, &mut x_of, &mut slots, card_w + GAP_X);
    }
    let mut in_parent_cycle: Vec<&str> = visible_ids
        .iter()
        .map(String::as_str)
        .filter(|id| !x_of.contains_key(id))
        .collect();
    in_parent_cycle.sort_by_key(|id| rank_key(state, id));
    for r in in_parent_cycle {
        if !x_of.contains_key(r) {
            place_subtree(r, &children, &mut x_of, &mut slots, card_w + GAP_X);
        }
    }
    for list in by_layer.values_mut() {
        list.sort_by_key(|id| x_of[id]);
    }

    let total_w = if slots == 0 {
        card_w + 2
    } else {
        slots * card_w + (slots - 1) * GAP_X + 2
    };
    let num_layers = by_layer.len();
    let total_h = if num_layers == 0 {
        CARD_H + 2
    } else {
        num_layers * CARD_H + (num_layers - 1) * GAP_Y + 2
    };

    let mut nodes = Vec::new();
    for (layer_idx, (_, ids)) in by_layer.into_iter().enumerate() {
        let y = 1 + layer_idx * (CARD_H + GAP_Y);
        for id in ids {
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
                x: x_of[id],
                y,
                card_w,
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
    styles: Vec<Vec<Style>>,
    /// Bitmask for orthogonal edge segments per cell: 1=up, 2=down, 4=left, 8=right
    edge_mask: Vec<Vec<u8>>,
}

const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

fn mask_to_box_char(mask: u8) -> char {
    match mask {
        m if m == (UP | DOWN) => '│',
        m if m == (LEFT | RIGHT) => '─',
        m if m == (DOWN | RIGHT) => '┌',
        m if m == (DOWN | LEFT) => '┐',
        m if m == (UP | RIGHT) => '└',
        m if m == (UP | LEFT) => '┘',
        m if m == (UP | DOWN | RIGHT) => '├',
        m if m == (UP | DOWN | LEFT) => '┤',
        m if m == (DOWN | LEFT | RIGHT) => '┬',
        m if m == (UP | LEFT | RIGHT) => '┴',
        m if m == (UP | DOWN | LEFT | RIGHT) => '┼',
        m if (m & (UP | DOWN)) != 0 => '│',
        m if (m & (LEFT | RIGHT)) != 0 => '─',
        _ => ' ',
    }
}

impl Grid {
    fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            cells: vec![vec![' '; w]; h],
            styles: vec![vec![Style::Plain; w]; h],
            edge_mask: vec![vec![0; w]; h],
        }
    }

    fn or_edge(&mut self, x: usize, y: usize, bits: u8) {
        if x < self.w && y < self.h {
            self.edge_mask[y][x] |= bits;
            self.cells[y][x] = mask_to_box_char(self.edge_mask[y][x]);
            self.styles[y][x] = Style::Edge;
        }
    }

    fn set_styled(&mut self, x: usize, y: usize, ch: char, style: Style) {
        if x < self.w && y < self.h {
            self.cells[y][x] = ch;
            self.styles[y][x] = style;
        }
    }

    fn write_str(&mut self, x: usize, y: usize, text: &str, style: Style) {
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
            self.styles[y][cx] = style;
            if cw == 2 && cx + 1 < self.w {
                self.cells[y][cx + 1] = '\0';
                self.styles[y][cx + 1] = style;
            }
            cx += cw;
        }
    }
}

fn render_canvas(layout: &GraphLayout, selected: Option<&str>) -> Grid {
    let mut grid = Grid::new(layout.canvas_w, layout.canvas_h);
    let by_id: BTreeMap<&str, &GraphNode> =
        layout.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // Draw edges using bitmask junctions so corners (┌ ┐ └ ┘ ┬ ┴ ┼) are always crisp
    let mut arrow_tips: Vec<(usize, usize)> = Vec::new();
    for edge in &layout.edges {
        let (Some(from), Some(to)) = (by_id.get(edge.from.as_str()), by_id.get(edge.to.as_str()))
        else {
            continue;
        };
        let fx = from.x + from.card_w / 2;
        let fy = from.y + CARD_H;
        let tx = to.x + to.card_w / 2;
        let ty = to.y;
        if ty <= fy {
            continue;
        }
        let mid_y = ty.saturating_sub(2).max(fy);
        if fx == tx {
            for y in fy..ty.saturating_sub(1) {
                grid.or_edge(fx, y, UP | DOWN);
            }
        } else {
            // Vertical drop from source to mid_y
            for y in fy..mid_y {
                grid.or_edge(fx, y, UP | DOWN);
            }
            // Corner at (fx, mid_y)
            let hdir = if tx > fx { RIGHT } else { LEFT };
            grid.or_edge(fx, mid_y, UP | hdir);
            // Horizontal segment between fx and tx
            let (lo, hi) = if fx < tx { (fx, tx) } else { (tx, fx) };
            for x in (lo + 1)..hi {
                grid.or_edge(x, mid_y, LEFT | RIGHT);
            }
            // Corner at (tx, mid_y)
            let back = if tx > fx { LEFT } else { RIGHT };
            grid.or_edge(tx, mid_y, DOWN | back);
            // Vertical drop from mid_y + 1 to arrow row
            for y in (mid_y + 1)..ty.saturating_sub(1) {
                grid.or_edge(tx, y, UP | DOWN);
            }
        }
        arrow_tips.push((tx, ty.saturating_sub(1)));
    }
    for (ax, ay) in arrow_tips {
        grid.set_styled(ax, ay, '▼', Style::Edge);
    }

    // Draw node cards on top of edges
    for node in &layout.nodes {
        let is_sel = selected == Some(node.id.as_str());
        let style = state_style(node.state, is_sel);
        let (tl, tr, bl, br, h, v) = if is_sel {
            ('┏', '┓', '┗', '┛', '━', '┃')
        } else {
            ('┌', '┐', '└', '┘', '─', '│')
        };
        let inner_w = node.card_w - 2;
        let top = format!("{tl}{}{tr}", h.to_string().repeat(inner_w));
        let bot = format!("{bl}{}{br}", h.to_string().repeat(inner_w));
        let line1_text = format!(" {} {}", state_icon(node.state), node.title);
        let line1 = format!("{v}{}{v}", pad_or_trim(&line1_text, inner_w));
        let line2_text = format!(" {} ({})", node.badge, node.priority_label);
        let line2 = format!("{v}{}{v}", pad_or_trim(&line2_text, inner_w));
        grid.write_str(node.x, node.y, &top, style);
        grid.write_str(node.x, node.y + 1, &line1, style);
        grid.write_str(node.x, node.y + 2, &line2, style);
        grid.write_str(node.x, node.y + 3, &bot, style);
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
    let target_x = (node.x + node.card_w / 2).saturating_sub(vp_w / 2);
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
        let right = node.x + node.card_w;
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
    let cx = (cur.x + cur.card_w / 2) as isize;
    let cy = (cur.y + CARD_H / 2) as isize;
    let mut best: Option<(isize, &GraphNode)> = None;
    for cand in &layout.nodes {
        if cand.id == cur.id {
            continue;
        }
        let tx = (cand.x + cand.card_w / 2) as isize - cx;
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

fn wrap_ansi(text: &str, code: &str, color: bool) -> String {
    if color && !code.is_empty() {
        format!("{code}{text}\x1b[0m")
    } else {
        text.into()
    }
}

fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![String::new()];
    }
    let mut lines = Vec::new();
    for raw_line in text.lines() {
        if raw_line.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut w = 0;
        for ch in raw_line.chars() {
            let ch = if ch.is_control() { ' ' } else { ch };
            let cw = ch.width().unwrap_or(0);
            if w + cw > max_width && !cur.is_empty() {
                lines.push(cur);
                cur = String::new();
                w = 0;
            }
            cur.push(ch);
            w += cw;
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn section_heading(title: &str, w: usize, color: bool) -> String {
    let prefix = format!(" ── {title} ");
    let used: usize = prefix.chars().map(|c| c.width().unwrap_or(0)).sum();
    let rest = w.saturating_sub(used + 1);
    let line = format!("{prefix}{}", "─".repeat(rest));
    wrap_ansi(&pad_or_trim(&line, w), "\x1b[1;36m", color)
}

fn kv_line(label: &str, value: &str, value_ansi: &str, w: usize, color: bool) -> String {
    let key_w = 12;
    let key = wrap_ansi(
        &pad_or_trim(&format!("  {label}"), key_w),
        "\x1b[90m",
        color,
    );
    let val_w = w.saturating_sub(key_w + 1);
    let val = wrap_ansi(&pad_or_trim(value, val_w), value_ansi, color);
    format!("{key} {val}")
}

fn state_badge_ansi(state: IssueState) -> (&'static str, &'static str) {
    match state {
        IssueState::WaitingHuman => ("! WAITING HUMAN", "\x1b[1;30;43m"),
        IssueState::InProgress => ("* IN PROGRESS", "\x1b[1;30;46m"),
        IssueState::Review => ("R IN REVIEW", "\x1b[1;37;45m"),
        IssueState::Done => ("✓ DONE", "\x1b[1;30;42m"),
        IssueState::Todo => ("○ TODO", "\x1b[1;37;100m"),
        IssueState::Stale => ("? STALE", "\x1b[1;37;41m"),
    }
}

fn priority_ansi(p: Priority) -> &'static str {
    match p {
        Priority::P0 => "\x1b[1;31m",
        Priority::P1 => "\x1b[1;33m",
        Priority::P2 => "\x1b[36m",
        Priority::P3 => "\x1b[90m",
    }
}

fn render_detail(state: &State, view_state: &mut ViewState, w: usize, h: usize) -> String {
    let color = view_state.color;
    let mut lines: Vec<String> = Vec::new();

    if let Some(id) = view_state.selected.as_deref()
        && let Some(issue) = state.issues.get(id)
    {
        let st = state.issue_state(id);
        let (st_label, st_ansi) = state_badge_ansi(st);
        let prio_label = word(issue.priority).to_uppercase();

        // Hero block: badge + priority + bold title
        lines.push(String::new());
        let badge_part = wrap_ansi(&format!(" {st_label} "), st_ansi, color);
        let prio_part = wrap_ansi(
            &format!(" {prio_label} "),
            priority_ansi(issue.priority),
            color,
        );
        let id_part = wrap_ansi(id, "\x1b[90m", color);
        lines.push(format!(" {badge_part} {prio_part} {id_part}"));
        lines.push(String::new());
        for tline in wrap_text(&issue.title, w.saturating_sub(2)) {
            lines.push(wrap_ansi(
                &pad_or_trim(&format!(" {tline}"), w),
                "\x1b[1;97m",
                color,
            ));
        }
        // Section: Completion criteria
        let source = std::iter::successors(Some(issue), |i| {
            i.parent.as_ref().and_then(|p| state.issues.get(p))
        })
        .find(|i| !i.completion_criteria.is_empty());
        if let Some(source) = source {
            lines.push(String::new());
            let heading = if std::ptr::eq(source, issue) {
                "完了条件 (Done when)".into()
            } else {
                format!("完了条件 (親: {})", source.title)
            };
            lines.push(section_heading(&heading, w, color));
            for c in &source.completion_criteria {
                let (tag, tag_ansi) = match c.verdict {
                    Some(Verdict::Verified) => ("[✓ VERIFIED]", "\x1b[1;32m"),
                    Some(Verdict::NotVerified) => ("[✗ FAILED  ]", "\x1b[1;31m"),
                    Some(Verdict::Inconclusive) => ("[? INCONCL ]", "\x1b[1;33m"),
                    None if c.human => ("[! HUMAN   ]", "\x1b[1;33m"),
                    None => ("[○ PENDING ]", "\x1b[90m"),
                };
                let prefix = format!("  {} ", wrap_ansi(tag, tag_ansi, color));
                let text_w = w.saturating_sub(16);
                let wrapped = wrap_text(&c.text, text_w.max(12));
                if let Some((first, rest)) = wrapped.split_first() {
                    lines.push(format!("{prefix}{first}"));
                    for r in rest {
                        lines.push(format!("                {r}"));
                    }
                }
                if let Some(cmd) = &c.check {
                    lines.push(wrap_ansi(
                        &pad_or_trim(&format!("                cmd: {cmd}"), w),
                        "\x1b[90m",
                        color,
                    ));
                }
            }
        }

        if let Some(desc) = &issue.description {
            lines.push(String::new());
            for dline in wrap_text(desc, w.saturating_sub(4)) {
                lines.push(pad_or_trim(&format!("  {dline}"), w));
            }
        }

        // Section: Overview metadata
        lines.push(String::new());
        lines.push(section_heading("概要", w, color));
        let req = match &issue.requested_by {
            Requester::Human => "human".into(),
            Requester::Agent(a) => a.harness.clone(),
        };
        lines.push(kv_line("Requester", &req, "", w, color));
        if let Some(a) = &issue.assignee {
            let mut txt = a.harness.clone();
            if let Some(m) = &a.model {
                txt.push_str(&format!("/{m}"));
            }
            if let Some(sid) = &a.session {
                txt.push_str(&format!(" ({sid})"));
            }
            lines.push(kv_line("Assignee", &txt, "\x1b[36m", w, color));
        }
        if !issue.sessions.is_empty() {
            let sess: Vec<String> = issue
                .sessions
                .iter()
                .map(|a| match &a.session {
                    Some(sid) => format!("{}:{sid}", a.harness),
                    None => a.harness.clone(),
                })
                .collect();
            lines.push(kv_line("Sessions", &sess.join(", "), "\x1b[36m", w, color));
        }
        if let Some(wt) = &issue.worktree_path {
            lines.push(kv_line("Worktree", wt, "", w, color));
        }
        if let Some(pr) = &issue.links.pr {
            let pr_st = issue
                .pr_state
                .map(|s| format!(" [{}]", word(s)))
                .unwrap_or_default();
            lines.push(kv_line("PR", &format!("{pr}{pr_st}"), "\x1b[35m", w, color));
        }
        if !issue.blocked_by.is_empty() {
            let blockers: Vec<String> = issue
                .blocked_by
                .iter()
                .map(|b| {
                    let bst = state.issue_state(b);
                    format!("{} {}", state_icon(bst), state.issues[b].title)
                })
                .collect();
            lines.push(kv_line("Blocked by", &blockers.join(", "), "", w, color));
        }
        if let Some(due) = &issue.due_date {
            lines.push(kv_line("Due", due, "\x1b[33m", w, color));
        }

        // Section: Asks
        let asks: Vec<_> = state.asks.values().filter(|a| a.issue == id).collect();
        if !asks.is_empty() {
            lines.push(String::new());
            lines.push(section_heading("質問 (Asks)", w, color));
            for ask in asks {
                if let Some(ans) = &ask.answer {
                    lines.push(wrap_ansi(
                        &pad_or_trim(&format!("  ✓ {} -> {ans}", ask.ask), w),
                        "\x1b[90m",
                        color,
                    ));
                } else {
                    for aline in wrap_text(&format!("! ASK: {}", ask.ask), w.saturating_sub(4)) {
                        lines.push(wrap_ansi(
                            &pad_or_trim(&format!("  {aline}"), w),
                            "\x1b[1;33m",
                            color,
                        ));
                    }
                }
            }
        }

        // Section: Hypotheses
        let hyps: Vec<_> = state
            .hypotheses
            .values()
            .filter(|h| h.issue == id)
            .collect();
        if !hyps.is_empty() {
            lines.push(String::new());
            lines.push(section_heading("仮説・検証 (Hypotheses)", w, color));
            for hyp in hyps {
                let st_w = word(hyp.status);
                lines.push(pad_or_trim(&format!("  [{st_w}] {}", hyp.statement), w));
            }
        }

        // Section: Sub-issues
        let children: Vec<_> = state
            .issues
            .iter()
            .filter(|(_, child)| child.parent.as_deref() == Some(id))
            .collect();
        if !children.is_empty() {
            lines.push(String::new());
            let prog = state
                .progress(id)
                .map(|(d, t)| format!(" ({d}/{t})"))
                .unwrap_or_default();
            lines.push(section_heading(&format!("サブタスク{prog}"), w, color));
            for (cid, child) in children {
                let cst = state.issue_state(cid);
                let icon = state_icon(cst);
                let ansi = state_style(cst, false).ansi();
                lines.push(wrap_ansi(
                    &pad_or_trim(&format!("  {icon} {}", child.title), w),
                    ansi,
                    color,
                ));
            }
        }
    } else {
        lines.push(" No issue selected.".into());
    }

    let body_h = h.saturating_sub(4).max(4);
    let max_scroll = lines.len().saturating_sub(body_h);
    view_state.detail_scroll = view_state.detail_scroll.min(max_scroll);

    let scroll_hint = if max_scroll > 0 {
        format!("  ({}/{})", view_state.detail_scroll + 1, max_scroll + 1)
    } else {
        String::new()
    };
    let header = format!(" [DETAIL]{scroll_hint}");

    let mut out = String::new();
    out.push_str(&wrap_ansi(&pad_or_trim(&header, w), "\x1b[1;37;44m", color));
    out.push('\n');
    out.push_str(&wrap_ansi(&"─".repeat(w), "\x1b[90m", color));
    out.push('\n');

    for i in 0..body_h {
        let idx = view_state.detail_scroll + i;
        if let Some(line) = lines.get(idx) {
            out.push_str(line);
        } else {
            out.push_str(&" ".repeat(w));
        }
        out.push('\n');
    }

    out.push_str(&wrap_ansi(&"─".repeat(w), "\x1b[90m", color));
    out.push('\n');
    let footer = view_state
        .status_msg
        .as_deref()
        .unwrap_or(" [j/k/↑↓]Scroll  [y]Approve/Ack  [f]Jump  [Enter/Esc]Back");
    out.push_str(&wrap_ansi(&pad_or_trim(footer, w), "\x1b[90m", color));
    out
}

pub fn render_frame(
    state: &State,
    view_state: &mut ViewState,
    term_w: usize,
    term_h: usize,
) -> String {
    let w = term_w.max(36);
    let h = term_h.max(12);
    let card_w = card_width_for(w);
    let layout = build_layout(
        state,
        view_state.active_only,
        view_state.collapse_done,
        card_w,
    );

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
        return render_detail(state, view_state, w, h);
    }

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
        " [!]Human:{human_cnt}  [*]Run:{run_cnt}  [✓]Hid:{}  {}",
        layout.hidden_done,
        off_tags.join(" ")
    );

    let mut out = String::new();
    out.push_str(&wrap_ansi(
        &pad_or_trim(&header, w),
        "\x1b[1;37;44m",
        view_state.color,
    ));
    out.push('\n');
    out.push_str(&wrap_ansi(&"─".repeat(w), "\x1b[90m", view_state.color));
    out.push('\n');

    if layout.nodes.is_empty() {
        out.push_str(&pad_or_trim(
            " (no issues to display; press c to toggle done, or run `daglite graph --demo`)",
            w,
        ));
        out.push('\n');
        for _ in 1..vp_h {
            out.push_str(&" ".repeat(w));
            out.push('\n');
        }
    } else {
        let grid = render_canvas(&layout, view_state.selected.as_deref());
        // Center canvas horizontally when narrower than viewport
        let left_pad = vp_w.saturating_sub(grid.w) / 2;
        for vy in 0..vp_h {
            let gy = view_state.cam_y + vy;
            let mut row = String::new();
            let mut col_used = 0;
            if left_pad > 0 {
                row.push_str(&" ".repeat(left_pad));
                col_used += left_pad;
            }
            let mut active_style = Style::Plain;
            if gy < grid.h {
                let mut gx = view_state.cam_x;
                while col_used < vp_w && gx < grid.w {
                    let ch = grid.cells[gy][gx];
                    let st = grid.styles[gy][gx];
                    if ch == '\0' {
                        if view_state.color && active_style != Style::Plain {
                            row.push_str("\x1b[0m");
                            active_style = Style::Plain;
                        }
                        row.push(' ');
                        col_used += 1;
                        gx += 1;
                        continue;
                    }
                    let cw = ch.width().unwrap_or(1);
                    if col_used + cw > vp_w {
                        if view_state.color && active_style != Style::Plain {
                            row.push_str("\x1b[0m");
                            active_style = Style::Plain;
                        }
                        row.push(' ');
                        col_used += 1;
                        break;
                    }
                    if view_state.color && st != active_style {
                        row.push_str("\x1b[0m");
                        row.push_str(st.ansi());
                        active_style = st;
                    }
                    row.push(ch);
                    col_used += cw;
                    gx += cw;
                }
            }
            if view_state.color && active_style != Style::Plain {
                row.push_str("\x1b[0m");
            }
            if col_used < vp_w {
                row.push_str(&" ".repeat(vp_w - col_used));
            }
            out.push_str(&row);
            out.push('\n');
        }
    }

    out.push_str(&wrap_ansi(&"─".repeat(w), "\x1b[90m", view_state.color));
    out.push('\n');

    if let Some(sel_id) = view_state.selected.as_deref()
        && let Some(issue) = state.issues.get(sel_id)
    {
        let st = word(state.issue_state(sel_id));
        let title_line = format!(" [{st}/{}] {}", word(issue.priority), issue.title);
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
            .unwrap_or("Enter で詳細・完了条件を確認");
        out.push_str(&wrap_ansi(
            &pad_or_trim(&title_line, w),
            "\x1b[1m",
            view_state.color,
        ));
        out.push('\n');
        out.push_str(&pad_or_trim(
            view_state.status_msg.as_deref().unwrap_or(detail),
            w,
        ));
        out.push('\n');
    } else {
        out.push_str(&pad_or_trim(" No selection", w));
        out.push('\n');
        out.push_str(&pad_or_trim(
            view_state.status_msg.as_deref().unwrap_or(""),
            w,
        ));
        out.push('\n');
    }

    let keys = " [hjkl/↑↓←→]Move [n]Human [Enter]Info [f]Jump [y]Approve/Ack [c]Done [q]Quit";
    out.push_str(&wrap_ansi(
        &pad_or_trim(keys, w),
        "\x1b[90m",
        view_state.color,
    ));
    out
}

/// Run `stty` with `/dev/tty` attached to stdin so it works identically on both
/// GNU coreutils `stty` (which rejects `-f`) and macOS BSD `stty`.
fn stty_on_tty(args: &[&str]) -> Option<std::process::Output> {
    let tty = OpenOptions::new().read(true).open("/dev/tty").ok()?;
    Command::new("stty")
        .args(args)
        .stdin(Stdio::from(tty))
        .output()
        .ok()
}

fn terminal_size() -> (usize, usize) {
    if let Some(output) = stty_on_tty(&["size"])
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
        let saved = stty_on_tty(&["-g"])
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        let _ = stty_on_tty(&["raw", "-echo", "min", "1", "time", "0"]);
        Self { saved }
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        if let Some(saved) = &self.saved {
            let _ = stty_on_tty(&[saved]);
        } else {
            let _ = stty_on_tty(&["sane"]);
        }
    }
}

pub fn demo_state() -> State {
    let mk = |id: &str,
              title: &str,
              desc: &str,
              prio: Priority,
              blocked_by: Vec<&str>,
              assignee: Option<&str>,
              human_gate: bool| Event {
        id: id.into(),
        ts: id.into(),
        by: By::Human,
        body: Body::IssueCreated {
            requested_by: Requester::Human,
            completion_criteria: vec![Criterion {
                text: if human_gate {
                    "人間が承認する".into()
                } else {
                    "自動テスト通過".into()
                },
                check: (!human_gate).then(|| "cargo test".into()),
                human: human_gate,
            }],
            fields: IssueFields {
                title: Some(title.into()),
                description: Some(desc.into()),
                priority: Some(prio),
                blocked_by: (!blocked_by.is_empty())
                    .then(|| blocked_by.into_iter().map(Into::into).collect()),
                assignee: assignee.map(|h| AgentRef {
                    harness: h.into(),
                    model: None,
                    session: Some(format!("sess-{id}")),
                }),
                ..IssueFields::default()
            },
        },
    };
    let events = vec![
        mk(
            "d1",
            "要件整理",
            "認証リファクタの範囲と移行方針を確定",
            Priority::P1,
            vec![],
            Some("claude"),
            false,
        ),
        Event {
            id: "d1_close".into(),
            ts: "d1_close".into(),
            by: By::Agent,
            body: Body::IssueClosed { issue: "d1".into() },
        },
        mk(
            "d2",
            "認証方式の選定",
            "仮説A(JWT) vs 仮説B(Session) の比較完了。方針の承認待ち",
            Priority::P0,
            vec!["d1"],
            Some("claude"),
            true,
        ),
        mk(
            "d3",
            "DBスキーマ変更",
            "sessionsテーブルのマイグレーションとロールバック手順を実装中",
            Priority::P1,
            vec!["d1"],
            Some("codex"),
            false,
        ),
        Event {
            id: "d3_run".into(),
            ts: "d3_run".into(),
            by: By::Ingest,
            body: Body::AgentStatusObserved {
                issue: "d3".into(),
                pane: "wR1:p1".into(),
                agent: Some("codex".into()),
                status: AgentStatus::Working,
            },
        },
        mk(
            "d4",
            "キャッシュ層設計",
            "Redis vs ローカルLRUのベンチマークPRを作成済み",
            Priority::P2,
            vec!["d1"],
            Some("pi"),
            false,
        ),
        Event {
            id: "d4_pr".into(),
            ts: "d4_pr".into(),
            by: By::Ingest,
            body: Body::PrObserved {
                issue: "d4".into(),
                state: PrState::Open,
            },
        },
        mk(
            "d5",
            "APIハンドラ実装",
            "認証ミドルウェアとトークン検証エンドポイントを実装",
            Priority::P1,
            vec!["d2", "d3"],
            None,
            false,
        ),
        mk(
            "d6",
            "E2Eテスト追加",
            "ログイン〜リフレッシュ〜失効までの統合テストを追加",
            Priority::P1,
            vec!["d4", "d5"],
            None,
            false,
        ),
    ];
    State::fold(&events).expect("demo state folds cleanly")
}

pub fn render_once(
    store: Option<&Store>,
    width: usize,
    height: usize,
    collapse_done: bool,
    color: bool,
) -> Result<(), String> {
    let state = match store {
        Some(store) => State::fold(&store.events()?)?,
        None => demo_state(),
    };
    let mut vs = ViewState {
        collapse_done,
        color,
        ..ViewState::default()
    };
    println!("{}", render_frame(&state, &mut vs, width, height));
    Ok(())
}

fn read_key(tty_in: &mut std::fs::File) -> Result<Option<char>, String> {
    let mut first = [0u8; 1];
    match tty_in.read(&mut first) {
        Ok(0) => return Ok(None),
        Ok(_) => {}
        Err(e) => return Err(format!("read key: {e}")),
    }
    if first[0] != 0x1b {
        return Ok(Some(first[0] as char));
    }
    // Check if an escape sequence follows within 20ms using non-blocking stty timeout
    let mut seq = [0u8; 2];
    let _ = stty_on_tty(&["raw", "-echo", "min", "0", "time", "1"]);
    let n = tty_in.read(&mut seq).unwrap_or(0);
    let _ = stty_on_tty(&["raw", "-echo", "min", "1", "time", "0"]);
    if n == 2 && (seq[0] == b'[' || seq[0] == b'O') {
        return Ok(Some(match seq[1] {
            b'A' => 'k',
            b'B' => 'j',
            b'C' => 'l',
            b'D' => 'h',
            _ => '\0',
        }));
    }
    Ok(Some('\x1b'))
}

pub fn run_interactive(mut store: Option<&mut Store>) -> Result<(), String> {
    let mut tty_in = OpenOptions::new()
        .read(true)
        .open("/dev/tty")
        .map_err(|e| format!("open /dev/tty: {e}"))?;
    let mut out = io::stdout();
    let _raw = RawModeGuard::enter();
    let _ = write!(out, "\x1b[?1049h\x1b[?25l");
    let _ = out.flush();

    let mut vs = ViewState {
        collapse_done: store.is_some(),
        ..ViewState::default()
    };
    let mut jump_target: Option<String> = None;

    let result = loop {
        let state = match &store {
            Some(s) => match s.events().and_then(|ev| State::fold(&ev)) {
                Ok(s) => s,
                Err(e) => break Err(e),
            },
            None => demo_state(),
        };
        let (w, h) = terminal_size();
        let frame = render_frame(&state, &mut vs, w, h);
        let _ = write!(out, "\x1b[H\x1b[2J{}", frame.replace('\n', "\r\n"));
        let _ = out.flush();

        let key = match read_key(&mut tty_in) {
            Ok(Some(k)) => k,
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        };
        vs.status_msg = None;

        let card_w = card_width_for(w.max(36));
        let layout = build_layout(&state, vs.active_only, vs.collapse_done, card_w);
        match key {
            'q' | '\x03' => break Ok(()),
            '\x1b' => {
                if vs.detail_open {
                    vs.detail_open = false;
                } else {
                    break Ok(());
                }
            }
            '\r' | '\n' => {
                vs.detail_open = !vs.detail_open;
                vs.detail_scroll = 0;
            }
            'h' if !vs.detail_open => {
                vs.selected = move_focus(&layout, vs.selected.as_deref(), -1, 0)
            }
            'l' if !vs.detail_open => {
                vs.selected = move_focus(&layout, vs.selected.as_deref(), 1, 0)
            }
            'k' => {
                if vs.detail_open {
                    vs.detail_scroll = vs.detail_scroll.saturating_sub(1);
                } else {
                    vs.selected = move_focus(&layout, vs.selected.as_deref(), 0, -1);
                }
            }
            'j' => {
                if vs.detail_open {
                    vs.detail_scroll = vs.detail_scroll.saturating_add(1);
                } else {
                    vs.selected = move_focus(&layout, vs.selected.as_deref(), 0, 1);
                }
            }
            'n' => vs.selected = next_human(&layout, vs.selected.as_deref()),
            'a' => vs.active_only = !vs.active_only,
            'c' => vs.collapse_done = !vs.collapse_done,
            'r' => {
                if let Some(s) = store.as_deref_mut() {
                    vs.status_msg = match ingest::reconcile(s, None) {
                        Ok(()) => Some("Reconciled.".into()),
                        Err(e) => Some(format!("Reconcile error: {e}")),
                    };
                } else {
                    vs.status_msg = Some("Demo mode (read-only).".into());
                }
            }
            'y' => {
                if let (Some(s), Some(id)) = (store.as_deref_mut(), vs.selected.clone()) {
                    let is_waiting = state.issue_state(&id) == IssueState::WaitingHuman;
                    let has_human_gate = state
                        .issues
                        .get(&id)
                        .is_some_and(|i| i.completion_criteria.iter().any(|c| c.human));
                    if is_waiting && has_human_gate {
                        vs.status_msg = match s.append(
                            By::Human,
                            Body::IssueApproved {
                                issue: id.clone(),
                                note: None,
                            },
                        ) {
                            Ok(_) => {
                                let _ = ingest::notify_coordinator(s, &id, "approved");
                                Some("Approved & notified coordinator.".into())
                            }
                            Err(e) => Some(format!("Approve error: {e}")),
                        };
                    } else {
                        vs.status_msg = match s.append(By::Human, Body::Acked { issue: id }) {
                            Ok(_) => Some("Acked.".into()),
                            Err(e) => Some(format!("Ack error: {e}")),
                        };
                    }
                } else {
                    vs.status_msg = Some("Demo mode (read-only).".into());
                }
            }
            'f' => {
                if store.is_some()
                    && let Some(id) = vs.selected.clone()
                {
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
    if let (Some(s), Some(issue)) = (store, jump_target) {
        view::jump(s, &issue)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn builds_layered_2d_layout_and_tracks_offscreen_human_nodes_on_mobile_width() {
        let state = demo_state();
        let layout = build_layout(&state, false, false, card_width_for(50));
        assert_eq!(layout.nodes.len(), 6);
        assert_eq!(layout.edges.len(), 7);
        let y1 = layout.nodes.iter().find(|n| n.id == "d1").unwrap().y;
        let y2 = layout.nodes.iter().find(|n| n.id == "d2").unwrap().y;
        let y5 = layout.nodes.iter().find(|n| n.id == "d5").unwrap().y;
        let y6 = layout.nodes.iter().find(|n| n.id == "d6").unwrap().y;
        assert!(y1 < y2 && y2 < y5 && y5 < y6);

        assert!(layout.canvas_w > 50);
        let mut vs = ViewState {
            selected: Some("d4".into()),
            collapse_done: false,
            color: false,
            ..ViewState::default()
        };
        let frame = render_frame(&state, &mut vs, 50, 24);
        assert!(frame.contains("◀!1"), "{frame}");
        assert!(frame.contains("キャッシュ層設計"), "{frame}");
        for line in frame.lines() {
            assert!(
                line.width() <= 50,
                "line width {} > 50: {line:?}",
                line.width()
            );
        }
    }

    fn tree_state(child_counts: &[usize]) -> State {
        let issue = |id: String, parent: Option<String>| Event {
            id: id.clone(),
            ts: id.clone(),
            by: By::Human,
            body: Body::IssueCreated {
                requested_by: Requester::Human,
                completion_criteria: vec![Criterion {
                    text: "done".into(),
                    check: None,
                    human: false,
                }],
                fields: IssueFields {
                    title: Some(id),
                    parent,
                    ..IssueFields::default()
                },
            },
        };
        let mut events = Vec::new();
        for (p, &n) in child_counts.iter().enumerate() {
            events.push(issue(format!("p{p}"), None));
            for c in 0..n {
                events.push(issue(format!("p{p}c{c}"), Some(format!("p{p}"))));
            }
        }
        State::fold(&events).expect("tree state folds cleanly")
    }

    #[test]
    fn tree_layout_centers_parents_and_keeps_their_edge_fans_apart() {
        let state = tree_state(&[4, 1, 0, 6, 3, 2]);
        let layout = build_layout(&state, false, false, card_width_for(80));
        let center = |id: &str| {
            let n = layout.nodes.iter().find(|n| n.id == id).unwrap();
            n.x + n.card_w / 2
        };
        let mut fans: Vec<(String, usize, usize)> = Vec::new();
        for parent in layout.nodes.iter().filter(|n| !n.id.contains('c')) {
            let child_xs: Vec<usize> = layout
                .edges
                .iter()
                .filter(|e| e.from == parent.id)
                .map(|e| center(&e.to))
                .collect();
            let Some((&lo, &hi)) = child_xs.iter().min().zip(child_xs.iter().max()) else {
                continue;
            };
            let pc = center(&parent.id);
            assert_eq!(
                pc,
                (lo + hi) / 2,
                "{} not centered over its children",
                parent.id
            );
            fans.push((parent.id.clone(), lo.min(pc), hi.max(pc)));
        }
        assert_eq!(fans.len(), 5);
        for (i, a) in fans.iter().enumerate() {
            for b in &fans[i + 1..] {
                assert!(a.2 < b.1 || b.2 < a.1, "fans overlap: {a:?} {b:?}");
            }
        }
        let mut cards: Vec<(usize, usize)> = layout.nodes.iter().map(|n| (n.y, n.x)).collect();
        cards.sort();
        for w in cards.windows(2) {
            assert!(
                w[0].0 != w[1].0 || w[0].1 + card_width_for(80) < w[1].1,
                "cards overlap: {w:?}"
            );
        }
    }

    #[test]
    fn next_human_jumps_and_camera_follows_to_keep_card_visible() {
        let state = demo_state();
        let layout = build_layout(&state, false, false, card_width_for(50));
        let mut vs = ViewState {
            selected: Some("d4".into()),
            collapse_done: false,
            color: false,
            ..ViewState::default()
        };
        vs.selected = next_human(&layout, vs.selected.as_deref());
        assert_eq!(vs.selected.as_deref(), Some("d2"));
        ensure_camera_follows(&layout, &mut vs, 50, 18);
        let off = offscreen_counts(&layout, vs.cam_x, vs.cam_y, 50, 18);
        assert_eq!(off.left_human + off.right_human, 0);
    }

    #[test]
    fn detail_view_renders_structured_sections_and_badges() {
        let state = demo_state();
        let mut vs = ViewState {
            selected: Some("d2".into()),
            detail_open: true,
            color: false,
            ..ViewState::default()
        };
        let frame = render_frame(&state, &mut vs, 60, 26);
        assert!(frame.contains("! WAITING HUMAN"), "{frame}");
        assert!(frame.contains("── 概要"), "{frame}");
        assert!(frame.contains("── 完了条件 (Done when)"), "{frame}");
        assert!(frame.contains("[! HUMAN   ]"), "{frame}");
        assert!(frame.contains("認証方式の選定"), "{frame}");
    }

    fn issue_event(id: &str, parent: Option<&str>, description: &str, criteria: &[&str]) -> Event {
        Event {
            id: id.into(),
            ts: id.into(),
            by: By::Human,
            body: Body::IssueCreated {
                requested_by: Requester::Human,
                completion_criteria: criteria
                    .iter()
                    .map(|text| Criterion {
                        text: (*text).into(),
                        check: None,
                        human: false,
                    })
                    .collect(),
                fields: IssueFields {
                    title: Some(format!("title-{id}")),
                    description: Some(description.into()),
                    parent: parent.map(Into::into),
                    ..IssueFields::default()
                },
            },
        }
    }

    fn detail_frame(events: &[Event], selected: &str) -> String {
        let state = State::fold(events).expect("events fold cleanly");
        let mut vs = ViewState {
            selected: Some(selected.into()),
            detail_open: true,
            collapse_done: false,
            color: false,
            ..ViewState::default()
        };
        render_frame(&state, &mut vs, 60, 20)
    }

    #[test]
    fn detail_view_shows_criteria_on_first_screen_despite_long_description() {
        let long = "長い説明文。".repeat(150);
        let events = [issue_event(
            "top",
            None,
            &long,
            &["first-check", "second-check"],
        )];
        let frame = detail_frame(&events, "top");
        println!("{frame}");
        assert!(frame.contains("── 完了条件 (Done when)"), "{frame}");
        assert!(frame.contains("[○ PENDING ] first-check"), "{frame}");
        assert!(frame.contains("[○ PENDING ] second-check"), "{frame}");
    }

    #[test]
    fn detail_view_shows_nearest_ancestor_criteria_for_sub_issue() {
        let events = [
            issue_event("top", None, "top", &["top-check"]),
            issue_event("mid", Some("top"), "mid", &[]),
            issue_event("leaf", Some("mid"), "leaf", &[]),
        ];
        let frame = detail_frame(&events, "leaf");
        println!("{frame}");
        assert!(frame.contains("── 完了条件 (親: title-top)"), "{frame}");
        assert!(frame.contains("[○ PENDING ] top-check"), "{frame}");
        assert!(!frame.contains("(Done when)"), "{frame}");
    }
}
