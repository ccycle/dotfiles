use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::process::{Command, Stdio};

use unicode_width::UnicodeWidthChar;

use crate::{ingest, view};
use daglite_core::model::{
    Actor, Check, CheckGate, CheckOutcome, ExternalLinks, HumanWaitReason, Issue, IssueStatus,
    Priority, PullRequestStatus, Requester, RunnerState, RunnerStatus, Session, Snapshot, word,
};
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
    pub status: IssueStatus,
    pub priority_label: String,
    pub badge: String,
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
}

#[derive(Debug, Clone)]
pub struct Tree {
    pub ids: Vec<String>,
    pub root: String,
    pub title: String,
    pub status: IssueStatus,
    pub done: usize,
    pub total: usize,
}

#[derive(Debug, Clone)]
pub struct Forest {
    pub trees: Vec<Tree>,
    pub hidden_completed: usize,
}

impl Forest {
    fn tree_of(&self, id: &str) -> Option<usize> {
        self.trees
            .iter()
            .position(|t| t.ids.iter().any(|i| i == id))
    }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Graph,
}

#[derive(Debug, Clone)]
pub struct ViewState {
    pub focus: Focus,
    pub selected: Option<String>,
    pub cam_x: usize,
    pub cam_y: usize,
    pub active_only: bool,
    pub collapse_completed: bool,
    pub detail_open: bool,
    pub detail_scroll: usize,
    pub color: bool,
    pub status_msg: Option<String>,
    pub sidebar: Option<bool>,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            focus: Focus::List,
            selected: None,
            cam_x: 0,
            cam_y: 0,
            active_only: false,
            collapse_completed: true,
            detail_open: false,
            detail_scroll: 0,
            color: true,
            status_msg: None,
            sidebar: None,
        }
    }
}

const NARROW_W: usize = 64;
const SIDEBAR_W: usize = 24;

fn card_width_for(term_w: usize) -> usize {
    if term_w < NARROW_W {
        22
    } else if term_w < 100 {
        24
    } else {
        26
    }
}

fn status_icon(status: &IssueStatus) -> char {
    match status {
        IssueStatus::NeedsHuman { .. } => '!',
        IssueStatus::InProgress => '*',
        IssueStatus::InReview => 'R',
        IssueStatus::Ready => '○',
        IssueStatus::Blocked { .. } => '⊘',
        IssueStatus::Deferred => '⏸',
        IssueStatus::Completed => '✓',
        IssueStatus::Stale => '?',
    }
}

fn status_style(status: &IssueStatus, selected: bool) -> Style {
    if selected {
        return Style::Selected;
    }
    match status {
        IssueStatus::NeedsHuman { .. } => Style::Human,
        IssueStatus::InProgress => Style::Running,
        IssueStatus::InReview => Style::Review,
        IssueStatus::Completed | IssueStatus::Deferred => Style::Done,
        IssueStatus::Ready | IssueStatus::Blocked { .. } | IssueStatus::Stale => Style::Plain,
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

fn rank_key<'a>(snap: &Snapshot, id: &'a str) -> (u8, u8, &'a str) {
    let human_rank = u8::from(!snap.status_of(id).is_needs_human());
    (human_rank, snap.issues[id].priority as u8, id)
}

fn urgency(status: &IssueStatus) -> u8 {
    match status {
        IssueStatus::NeedsHuman { .. } => 0,
        IssueStatus::InProgress => 1,
        IssueStatus::InReview => 2,
        IssueStatus::Ready => 3,
        IssueStatus::Blocked { .. } => 4,
        IssueStatus::Stale => 5,
        IssueStatus::Deferred => 6,
        IssueStatus::Completed => 7,
    }
}

fn components<'a>(snap: &'a Snapshot, ids: &BTreeSet<&'a str>) -> Vec<Vec<&'a str>> {
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for &id in ids {
        let issue = &snap.issues[id];
        for n in issue.parent_id.iter().chain(&issue.blocked_by) {
            if let Some(&n) = ids.get(n.as_str()) {
                adj.entry(id).or_default().push(n);
                adj.entry(n).or_default().push(id);
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &start in ids {
        if !seen.insert(start) {
            continue;
        }
        let mut comp = vec![start];
        let mut i = 0;
        while i < comp.len() {
            for &n in adj.get(comp[i]).into_iter().flatten() {
                if seen.insert(n) {
                    comp.push(n);
                }
            }
            i += 1;
        }
        comp.sort_unstable();
        out.push(comp);
    }
    out
}

pub fn forest(snap: &Snapshot, active_only: bool, collapse_completed: bool) -> Forest {
    let hide = active_only || collapse_completed;
    let all: BTreeSet<&str> = snap.issues.keys().map(String::as_str).collect();
    let visible: BTreeSet<&str> = all
        .iter()
        .copied()
        .filter(|id| !(hide && snap.status_of(id) == IssueStatus::Completed))
        .collect();
    let whole = components(snap, &all);
    let mut trees: Vec<Tree> = components(snap, &visible)
        .into_iter()
        .map(|ids| {
            let has_visible_parent = |id: &&str| {
                let i = &snap.issues[*id];
                i.parent_id
                    .iter()
                    .chain(&i.blocked_by)
                    .any(|p| visible.contains(p.as_str()))
            };
            let root = ids
                .iter()
                .copied()
                .filter(|id| !has_visible_parent(id))
                .min_by_key(|id| rank_key(snap, id))
                .or_else(|| ids.iter().copied().min_by_key(|id| rank_key(snap, id)))
                .expect("a component is never empty");
            let status = ids
                .iter()
                .map(|id| snap.status_of(id))
                .min_by_key(urgency)
                .expect("a component is never empty");
            let unfiltered = whole
                .iter()
                .find(|c| c.contains(&root))
                .expect("every visible issue is in an unfiltered component");
            let done = unfiltered
                .iter()
                .filter(|id| snap.status_of(id) == IssueStatus::Completed)
                .count();
            Tree {
                ids: ids.iter().map(|s| s.to_string()).collect(),
                root: root.into(),
                title: snap.issues[root].title.clone(),
                status,
                done,
                total: unfiltered.len(),
            }
        })
        .collect();
    trees.sort_by(|a, b| rank_key(snap, &a.root).cmp(&rank_key(snap, &b.root)));
    Forest {
        trees,
        hidden_completed: all.len() - visible.len(),
    }
}

pub fn build_layout(snap: &Snapshot, visible_ids: &[String], card_w: usize) -> GraphLayout {
    let visible_set: BTreeSet<&str> = visible_ids.iter().map(String::as_str).collect();

    let mut edges: Vec<GraphEdge> = Vec::new();
    let mut parents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for id in visible_ids {
        let issue = &snap.issues[id];
        if let Some(p) = issue.parent_id.as_deref()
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
    for id in visible_ids {
        depth_of(id.as_str(), &parents, &mut layers, &mut visiting);
    }

    let mut by_layer: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    for id in visible_ids {
        let l = *layers.get(id.as_str()).unwrap_or(&0);
        by_layer.entry(l).or_default().push(id.as_str());
    }
    let mut children: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    let mut roots: Vec<&str> = Vec::new();
    for id in visible_ids {
        let layer = layers[id.as_str()];
        let tree_parent = snap.issues[id]
            .parent_id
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
        list.sort_by_key(|id| rank_key(snap, id));
    }
    roots.sort_by_key(|id| rank_key(snap, id));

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
    in_parent_cycle.sort_by_key(|id| rank_key(snap, id));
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
            let issue = &snap.issues[id];
            let status = snap.status_of(id);
            let badge = if status.is_needs_human() {
                "HUMAN".into()
            } else if status == IssueStatus::Deferred {
                "DEFERRED".into()
            } else if let Some(s) = issue.sessions.last() {
                s.harness.clone()
            } else if let Some((d, t)) = snap.progress(id) {
                format!("{d}/{t}")
            } else {
                status.name().to_string()
            };
            nodes.push(GraphNode {
                id: id.into(),
                title: issue.title.clone(),
                status,
                priority_label: word(issue.priority),
                badge,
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
            for y in fy..mid_y {
                grid.or_edge(fx, y, UP | DOWN);
            }
            let hdir = if tx > fx { RIGHT } else { LEFT };
            grid.or_edge(fx, mid_y, UP | hdir);
            let (lo, hi) = if fx < tx { (fx, tx) } else { (tx, fx) };
            for x in (lo + 1)..hi {
                grid.or_edge(x, mid_y, LEFT | RIGHT);
            }
            let back = if tx > fx { LEFT } else { RIGHT };
            grid.or_edge(tx, mid_y, DOWN | back);
            for y in (mid_y + 1)..ty.saturating_sub(1) {
                grid.or_edge(tx, y, UP | DOWN);
            }
        }
        arrow_tips.push((tx, ty.saturating_sub(1)));
    }
    for (ax, ay) in arrow_tips {
        grid.set_styled(ax, ay, '▼', Style::Edge);
    }

    for node in &layout.nodes {
        let is_sel = selected == Some(node.id.as_str());
        let style = status_style(&node.status, is_sel);
        let (tl, tr, bl, br, h, v) = if is_sel {
            ('┏', '┓', '┗', '┛', '━', '┃')
        } else {
            ('┌', '┐', '└', '┘', '─', '│')
        };
        let inner_w = node.card_w - 2;
        let top = format!("{tl}{}{tr}", h.to_string().repeat(inner_w));
        let bot = format!("{bl}{}{br}", h.to_string().repeat(inner_w));
        let line1_text = format!(" {} {}", status_icon(&node.status), node.title);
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
        let is_human = node.status.is_needs_human();
        let is_run = node.status == IssueStatus::InProgress;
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

fn first_focus(layout: &GraphLayout) -> Option<String> {
    layout
        .nodes
        .iter()
        .find(|n| n.status.is_needs_human())
        .or_else(|| layout.nodes.first())
        .map(|n| n.id.clone())
}

fn selected_tree(
    snap: &Snapshot,
    forest: &Forest,
    view_state: &mut ViewState,
    card_w: usize,
) -> (usize, GraphLayout) {
    let ti = view_state
        .selected
        .as_deref()
        .and_then(|s| forest.tree_of(s))
        .or_else(|| forest.trees.iter().position(|t| t.status.is_needs_human()))
        .unwrap_or(0);
    let layout = build_layout(
        snap,
        forest.trees.get(ti).map_or(&[][..], |t| &t.ids),
        card_w,
    );
    if view_state
        .selected
        .as_deref()
        .is_none_or(|s| !layout.nodes.iter().any(|n| n.id == s))
    {
        view_state.selected = first_focus(&layout);
    }
    (ti, layout)
}

fn switch_tree(
    snap: &Snapshot,
    forest: &Forest,
    current: usize,
    forward: bool,
    card_w: usize,
) -> Option<String> {
    let n = forest.trees.len();
    if n == 0 {
        return None;
    }
    let next = if forward {
        (current + 1) % n
    } else {
        (current + n - 1) % n
    };
    first_focus(&build_layout(snap, &forest.trees[next].ids, card_w))
}

fn next_human(
    snap: &Snapshot,
    forest: &Forest,
    current: Option<&str>,
    card_w: usize,
) -> Option<String> {
    let humans: Vec<String> = forest
        .trees
        .iter()
        .flat_map(|t| build_layout(snap, &t.ids, card_w).nodes)
        .filter(|n| n.status.is_needs_human())
        .map(|n| n.id)
        .collect();
    if humans.is_empty() {
        return current.map(Into::into);
    }
    let idx = current
        .and_then(|c| humans.iter().position(|h| h == c))
        .map(|i| (i + 1) % humans.len())
        .unwrap_or(0);
    Some(humans[idx].clone())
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
    let key_w = 14;
    let key = wrap_ansi(
        &pad_or_trim(&format!("  {label}"), key_w),
        "\x1b[90m",
        color,
    );
    let val_w = w.saturating_sub(key_w + 1);
    let val = wrap_ansi(&pad_or_trim(value, val_w), value_ansi, color);
    format!("{key} {val}")
}

fn status_badge_ansi(status: &IssueStatus) -> (&'static str, &'static str) {
    match status {
        IssueStatus::NeedsHuman { .. } => ("! NEEDS HUMAN", "\x1b[1;30;43m"),
        IssueStatus::InProgress => ("* IN PROGRESS", "\x1b[1;30;46m"),
        IssueStatus::InReview => ("R IN REVIEW", "\x1b[1;37;45m"),
        IssueStatus::Completed => ("✓ COMPLETED", "\x1b[1;30;42m"),
        IssueStatus::Ready => ("○ READY", "\x1b[1;37;100m"),
        IssueStatus::Blocked { .. } => ("⊘ BLOCKED", "\x1b[1;37;100m"),
        IssueStatus::Deferred => ("⏸ DEFERRED", "\x1b[1;37;100m"),
        IssueStatus::Stale => ("? STALE", "\x1b[1;37;41m"),
    }
}

fn wait_reason_label(reason: HumanWaitReason) -> &'static str {
    match reason {
        HumanWaitReason::UnansweredQuestion => "Unanswered question",
        HumanWaitReason::PendingApproval => "Pending approval",
        HumanWaitReason::AgentBlocked => "Agent blocked",
        HumanWaitReason::InconclusiveCheck => "Inconclusive check",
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

fn render_detail(snap: &Snapshot, view_state: &mut ViewState, w: usize, h: usize) -> String {
    let color = view_state.color;
    let mut lines: Vec<String> = Vec::new();

    if let Some(id) = view_state.selected.as_deref()
        && let Some(issue) = snap.issues.get(id)
    {
        let status = snap.status_of(id);
        let (st_label, st_ansi) = status_badge_ansi(&status);
        let prio_label = word(issue.priority).to_uppercase();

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

        // Acceptance checks on first screen (with nearest ancestor fallback for sub-issues)
        let source = std::iter::successors(Some(issue), |i| {
            i.parent_id.as_ref().and_then(|p| snap.issues.get(p))
        })
        .find(|i| !i.checks.is_empty());
        if let Some(source) = source {
            lines.push(String::new());
            let heading = if std::ptr::eq(source, issue) {
                "Checks".into()
            } else {
                format!("Checks (parent: {})", source.title)
            };
            lines.push(section_heading(&heading, w, color));
            for c in &source.checks {
                let (tag, tag_ansi) = match c.outcome {
                    Some(CheckOutcome::Passed) => ("[✓ PASSED ]", "\x1b[1;32m"),
                    Some(CheckOutcome::Failed) => ("[✗ FAILED ]", "\x1b[1;31m"),
                    Some(CheckOutcome::Inconclusive) => ("[? UNSURE ]", "\x1b[1;33m"),
                    None if matches!(c.gate, CheckGate::Human) => ("[! HUMAN  ]", "\x1b[1;33m"),
                    None => ("[○ PENDING]", "\x1b[90m"),
                };
                let prefix = format!("  {} ", wrap_ansi(tag, tag_ansi, color));
                let text_w = w.saturating_sub(15);
                let wrapped = wrap_text(&c.description, text_w.max(12));
                if let Some((first, rest)) = wrapped.split_first() {
                    lines.push(format!("{prefix}{first}"));
                    for r in rest {
                        lines.push(format!("               {r}"));
                    }
                }
                if let Some(cmd) = c.gate.command() {
                    lines.push(wrap_ansi(
                        &pad_or_trim(&format!("               cmd: {cmd}"), w),
                        "\x1b[90m",
                        color,
                    ));
                }
                if let Some(note) = &c.note {
                    lines.push(wrap_ansi(
                        &pad_or_trim(&format!("               note: {note}"), w),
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

        lines.push(String::new());
        lines.push(section_heading("Summary", w, color));
        if let Some(reason) = status.wait_reason() {
            lines.push(kv_line(
                "Waiting for",
                wait_reason_label(reason),
                "\x1b[1;33m",
                w,
                color,
            ));
        }
        let req = match &issue.requested_by {
            Requester::Human => "human".into(),
            Requester::Agent(a) => a.harness.clone(),
        };
        lines.push(kv_line("Requester", &req, "", w, color));
        if !issue.sessions.is_empty() {
            let sess: Vec<String> = issue
                .sessions
                .iter()
                .map(|s| {
                    let mut txt = s.harness.clone();
                    if let Some(m) = &s.model {
                        txt.push_str(&format!("/{m}"));
                    }
                    if let Some(sid) = &s.session_id {
                        txt.push_str(&format!(" ({sid})"));
                    }
                    txt
                })
                .collect();
            lines.push(kv_line("Sessions", &sess.join(", "), "\x1b[36m", w, color));
        }
        if let Some(wt) = &issue.worktree_path {
            lines.push(kv_line("Worktree", wt, "", w, color));
        }
        for link in &issue.links.artifact {
            lines.push(kv_line("Artifact", link, "\x1b[36m", w, color));
        }
        if let Some(pr) = &issue.links.pull_request {
            let pr_st = issue
                .pull_request_status
                .map(|s| format!(" [{}]", word(s)))
                .unwrap_or_default();
            lines.push(kv_line(
                "Pull request",
                &format!("{pr}{pr_st}"),
                "\x1b[35m",
                w,
                color,
            ));
        }
        if !issue.blocked_by.is_empty() {
            let blockers: Vec<String> = issue
                .blocked_by
                .iter()
                .filter_map(|b| {
                    snap.issues.get(b).map(|bi| {
                        let bst = snap.status_of(b);
                        format!("{} {}", status_icon(&bst), bi.title)
                    })
                })
                .collect();
            lines.push(kv_line("Blocked by", &blockers.join(", "), "", w, color));
        }
        if let Some(due) = &issue.due_date {
            lines.push(kv_line("Due", due, "\x1b[33m", w, color));
        }

        let questions: Vec<_> = snap
            .questions
            .values()
            .filter(|q| q.issue_id == id)
            .collect();
        if !questions.is_empty() {
            lines.push(String::new());
            lines.push(section_heading("Questions", w, color));
            for q in questions {
                if let Some(ans) = &q.answer {
                    lines.push(wrap_ansi(
                        &pad_or_trim(&format!("  ✓ {} -> {ans}", q.prompt), w),
                        "\x1b[90m",
                        color,
                    ));
                } else {
                    for qline in
                        wrap_text(&format!("! QUESTION: {}", q.prompt), w.saturating_sub(4))
                    {
                        lines.push(wrap_ansi(
                            &pad_or_trim(&format!("  {qline}"), w),
                            "\x1b[1;33m",
                            color,
                        ));
                    }
                }
            }
        }

        let children: Vec<_> = snap
            .issues
            .iter()
            .filter(|(_, child)| child.parent_id.as_deref() == Some(id))
            .collect();
        if !children.is_empty() {
            lines.push(String::new());
            let prog = snap
                .progress(id)
                .map(|(d, t)| format!(" ({d}/{t})"))
                .unwrap_or_default();
            lines.push(section_heading(&format!("Sub-issues{prog}"), w, color));
            for (cid, child) in children {
                let cst = snap.status_of(cid);
                let icon = status_icon(&cst);
                let ansi = status_style(&cst, false).ansi();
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
    let footer = view_state.status_msg.as_deref().unwrap_or(
        " [j/k/↑↓]Scroll  [o]Open  [m]Comment  [y]Approve  [d]Defer  [f]Jump  [Enter/Esc]Back",
    );
    out.push_str(&wrap_ansi(&pad_or_trim(footer, w), "\x1b[90m", color));
    out
}

fn sidebar_shown(view_state: &ViewState, w: usize) -> bool {
    view_state.sidebar.unwrap_or(w >= NARROW_W) && w > SIDEBAR_W + 12
}

fn sidebar_lines(
    forest: &Forest,
    selected: usize,
    focus: Focus,
    rows: usize,
    color: bool,
) -> Vec<String> {
    let first = selected.saturating_sub(rows.saturating_sub(1));
    (0..rows)
        .map(|i| {
            let Some(t) = forest.trees.get(first + i) else {
                return " ".repeat(SIDEBAR_W);
            };
            let is_sel = first + i == selected;
            let prog = format!("{}/{}", t.done, t.total);
            let title_w = SIDEBAR_W.saturating_sub(4 + prog.len());
            let line = format!(
                "{}{} {} {prog}",
                match (is_sel, focus) {
                    (false, _) => ' ',
                    (true, Focus::List) => '▶',
                    (true, Focus::Graph) => '▷',
                },
                status_icon(&t.status),
                pad_or_trim(&t.title, title_w),
            );
            let strong = is_sel && focus == Focus::List;
            wrap_ansi(&line, status_style(&t.status, strong).ansi(), color)
        })
        .collect()
}

pub fn render_frame(
    snap: &Snapshot,
    view_state: &mut ViewState,
    term_w: usize,
    term_h: usize,
) -> String {
    let w = term_w.max(36);
    let h = term_h.max(12);
    let card_w = card_width_for(w);
    let forest = forest(snap, view_state.active_only, view_state.collapse_completed);
    let (tree_idx, layout) = selected_tree(snap, &forest, view_state, card_w);

    if view_state.detail_open {
        return render_detail(snap, view_state, w, h);
    }

    let show_sidebar = sidebar_shown(view_state, w);
    if !show_sidebar {
        view_state.focus = Focus::Graph;
    }
    let vp_h = h.saturating_sub(6).max(4);
    let vp_w = if show_sidebar { w - SIDEBAR_W - 1 } else { w };
    ensure_camera_follows(&layout, view_state, vp_w, vp_h);
    let off = offscreen_counts(&layout, view_state.cam_x, view_state.cam_y, vp_w, vp_h);

    let statuses: Vec<IssueStatus> = forest
        .trees
        .iter()
        .flat_map(|t| &t.ids)
        .map(|id| snap.status_of(id))
        .collect();
    let human_cnt = statuses.iter().filter(|s| s.is_needs_human()).count();
    let run_cnt = statuses
        .iter()
        .filter(|s| **s == IssueStatus::InProgress)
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
        " [!]Human:{human_cnt}  [*]Run:{run_cnt}  [✓]Hid:{}  Tree:{}/{}  {}",
        forest.hidden_completed,
        (tree_idx + 1).min(forest.trees.len()),
        forest.trees.len(),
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

    let mut rows: Vec<String> = Vec::with_capacity(vp_h);
    if layout.nodes.is_empty() {
        rows.push(pad_or_trim(
            " (no issues to display; press c to toggle completed, or run `daglite graph --demo`)",
            vp_w,
        ));
        rows.resize(vp_h, " ".repeat(vp_w));
    } else {
        let highlighted = view_state
            .selected
            .as_deref()
            .filter(|_| view_state.focus == Focus::Graph);
        let grid = render_canvas(&layout, highlighted);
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
            rows.push(row);
        }
    }

    let sidebar = if show_sidebar {
        sidebar_lines(&forest, tree_idx, view_state.focus, vp_h, view_state.color)
    } else {
        Vec::new()
    };
    for (i, row) in rows.iter().enumerate() {
        if let Some(side) = sidebar.get(i) {
            out.push_str(side);
            out.push_str(&wrap_ansi("│", Style::Edge.ansi(), view_state.color));
        }
        out.push_str(row);
        out.push('\n');
    }

    out.push_str(&wrap_ansi(&"─".repeat(w), "\x1b[90m", view_state.color));
    out.push('\n');

    if let Some(sel_id) = view_state.selected.as_deref()
        && let Some(issue) = snap.issues.get(sel_id)
    {
        let st = snap.status_of(sel_id).name();
        let title_line = format!(" [{st}/{}] {}", word(issue.priority), issue.title);
        let detail = issue
            .description
            .as_deref()
            .or_else(|| {
                snap.questions
                    .values()
                    .find(|q| q.issue_id == sel_id && q.answer.is_none())
                    .map(|q| q.prompt.as_str())
            })
            .unwrap_or("Enter: details and checks");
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

    let keys = match view_state.focus {
        Focus::List => " [↑↓/jk]Tree [Enter]Graph [s]Sidebar [n]Human [c]Done [q/Esc]Quit",
        Focus::Graph if show_sidebar => {
            " [hjkl/↑↓←→]Move [Enter]Info [Esc]Trees [s]Sidebar [n]Human [f]Jump [y]Approve [d]Defer [c]Done [q]Quit"
        }
        Focus::Graph => {
            " [hjkl/↑↓←→]Move [Enter]Info [s]Sidebar [n]Human [f]Jump [y]Approve [d]Defer [c]Done [q/Esc]Quit"
        }
    };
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

pub fn demo_snapshot() -> Snapshot {
    let mut snap = Snapshot::default();
    let mut add = |id: &str,
                   title: &str,
                   desc: &str,
                   prio: Priority,
                   blocked_by: Vec<&str>,
                   harness: Option<&str>,
                   human_gate: bool,
                   closed: bool,
                   working: bool,
                   pr_open: bool| {
        let mut runners = BTreeMap::new();
        if working {
            runners.insert(
                "wR1:p1".into(),
                RunnerState {
                    status: RunnerStatus::Working,
                    run_seq: 1,
                },
            );
        }
        let sessions = harness
            .map(|h| {
                vec![Session {
                    harness: h.into(),
                    model: None,
                    session_id: Some(format!("sess-{id}")),
                }]
            })
            .unwrap_or_default();
        snap.issues.insert(
            id.into(),
            Issue {
                id: id.into(),
                title: title.into(),
                description: Some(desc.into()),
                requested_by: Requester::Human,
                parent_id: None,
                blocked_by: blocked_by.into_iter().map(Into::into).collect(),
                priority: prio,
                due_date: None,
                checks: vec![Check {
                    id: format!("{id}#1"),
                    description: if human_gate {
                        "Human approval".into()
                    } else {
                        "Automated tests pass".into()
                    },
                    gate: if human_gate {
                        CheckGate::Human
                    } else {
                        CheckGate::Command {
                            command: "cargo test".into(),
                        }
                    },
                    outcome: closed.then_some(CheckOutcome::Passed),
                    note: None,
                }],
                sessions,
                worktree_path: None,
                links: ExternalLinks::default(),
                pull_request_status: pr_open.then_some(PullRequestStatus::Open),
                worktree_present: None,
                runners,
                deferred: false,
                started: false,
                closed,
                created_at: id.into(),
                updated_at: id.into(),
            },
        );
    };
    add(
        "d1",
        "Requirements",
        "Settle auth refactor scope and migration plan",
        Priority::P1,
        vec![],
        Some("claude"),
        false,
        true,
        false,
        false,
    );
    add(
        "d2",
        "Choose auth method",
        "JWT vs session comparison done; awaiting approval",
        Priority::P0,
        vec!["d1"],
        Some("claude"),
        true,
        false,
        false,
        false,
    );
    add(
        "d3",
        "DB schema change",
        "Writing sessions table migration and rollback",
        Priority::P1,
        vec!["d1"],
        Some("codex"),
        false,
        false,
        true,
        false,
    );
    add(
        "d4",
        "Cache layer design",
        "Redis vs local LRU benchmark PR is open",
        Priority::P2,
        vec!["d1"],
        Some("pi"),
        false,
        false,
        false,
        true,
    );
    add(
        "d5",
        "API handlers",
        "Auth middleware and token verification endpoint",
        Priority::P1,
        vec!["d2", "d3"],
        None,
        false,
        false,
        false,
        false,
    );
    add(
        "d6",
        "Add E2E tests",
        "Integration tests for login, refresh and expiry",
        Priority::P1,
        vec!["d4", "d5"],
        None,
        false,
        false,
        false,
        false,
    );
    add(
        "d7",
        "Documentation",
        "Update migration guide and runbook",
        Priority::P2,
        vec![],
        Some("codex"),
        false,
        false,
        true,
        false,
    );
    add(
        "d8",
        "Write migration guide",
        "Moving off old tokens; audience unconfirmed",
        Priority::P2,
        vec![],
        Some("claude"),
        true,
        false,
        false,
        false,
    );
    if let Some(d8) = snap.issues.get_mut("d8") {
        d8.parent_id = Some("d7".into());
    }
    snap
}

pub fn render_once(
    store: Option<&Store>,
    width: usize,
    height: usize,
    collapse_completed: bool,
    color: bool,
) -> Result<(), String> {
    let snap = match store {
        Some(store) => store.snapshot()?,
        None => demo_snapshot(),
    };
    let mut vs = ViewState {
        collapse_completed,
        color,
        ..ViewState::default()
    };
    println!("{}", render_frame(&snap, &mut vs, width, height));
    Ok(())
}

struct ResizeSignal {
    mask_while_waiting: libc::sigset_t,
    mask_before: libc::sigset_t,
}

enum Wake {
    Input,
    Resize,
}

extern "C" fn interrupt_the_wait(_: libc::c_int) {}

impl ResizeSignal {
    fn block() -> io::Result<Self> {
        unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = interrupt_the_wait as extern "C" fn(libc::c_int) as usize;
            let mut winch: libc::sigset_t = std::mem::zeroed();
            let mut mask_before: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut winch);
            libc::sigaddset(&mut winch, libc::SIGWINCH);
            if libc::sigaction(libc::SIGWINCH, &action, std::ptr::null_mut()) != 0
                || libc::pthread_sigmask(libc::SIG_BLOCK, &winch, &mut mask_before) != 0
            {
                return Err(io::Error::last_os_error());
            }
            let mut mask_while_waiting = mask_before;
            libc::sigdelset(&mut mask_while_waiting, libc::SIGWINCH);
            Ok(Self {
                mask_while_waiting,
                mask_before,
            })
        }
    }

    fn wait(&self, input: &impl AsRawFd) -> io::Result<Wake> {
        let fd = input.as_raw_fd();
        let ready = unsafe {
            let mut readable: libc::fd_set = std::mem::zeroed();
            libc::FD_SET(fd, &mut readable);
            libc::pselect(
                fd + 1,
                &mut readable,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
                &self.mask_while_waiting,
            )
        };
        if ready >= 0 {
            return Ok(Wake::Input);
        }
        match io::Error::last_os_error() {
            e if e.kind() == io::ErrorKind::Interrupted => Ok(Wake::Resize),
            e => Err(e),
        }
    }
}

impl Drop for ResizeSignal {
    fn drop(&mut self) {
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &self.mask_before, std::ptr::null_mut());
        }
    }
}

fn read_line(tty_in: &mut std::fs::File, out: &mut impl Write, prompt: &str, h: usize) -> String {
    let _ = stty_on_tty(&["-raw", "echo", "icanon"]);
    let _ = write!(out, "\x1b[{h};1H\x1b[2K{prompt}\x1b[?25h");
    let _ = out.flush();
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while let Ok(1) = tty_in.read(&mut byte) {
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
    }
    let _ = write!(out, "\x1b[?25l");
    let _ = stty_on_tty(&["raw", "-echo", "min", "1", "time", "0"]);
    String::from_utf8_lossy(&line).trim().to_string()
}

fn open_artifacts(issue: &Issue) -> Result<String, String> {
    if issue.links.artifact.is_empty() {
        return Err(
            "no artifact recorded; the agent sets one with daglite issue edit --artifact".into(),
        );
    }
    for link in &issue.links.artifact {
        let status = Command::new("open")
            .arg(link)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|e| format!("open {link}: {e}"))?;
        if !status.success() {
            return Err(format!("open {link}: {status}"));
        }
    }
    Ok(format!("Opened {}.", issue.links.artifact.join(", ")))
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

#[derive(Debug, PartialEq, Eq)]
enum Nav {
    Handled,
    Quit,
    Unhandled,
}

fn navigate(key: char, vs: &mut ViewState, snap: &Snapshot, forest: &Forest, w: usize) -> Nav {
    let w = w.max(36);
    let card_w = card_width_for(w);
    let (tree_idx, layout) = selected_tree(snap, forest, vs, card_w);
    let in_list = vs.focus == Focus::List;
    match key {
        'q' | '\x03' => return Nav::Quit,
        '\x1b' => {
            if vs.detail_open {
                vs.detail_open = false;
            } else if !in_list && sidebar_shown(vs, w) {
                vs.focus = Focus::List;
            } else {
                return Nav::Quit;
            }
        }
        '\r' | '\n' if in_list => vs.focus = Focus::Graph,
        '\r' | '\n' => {
            vs.detail_open = !vs.detail_open;
            vs.detail_scroll = 0;
        }
        'k' | 'j' if vs.detail_open => {
            vs.detail_scroll = if key == 'k' {
                vs.detail_scroll.saturating_sub(1)
            } else {
                vs.detail_scroll.saturating_add(1)
            };
        }
        'k' | 'j' if in_list => {
            vs.selected = switch_tree(snap, forest, tree_idx, key == 'j', card_w)
        }
        'h' | 'l' if vs.detail_open || in_list => {}
        'h' | 'j' | 'k' | 'l' => {
            let (dx, dy) = match key {
                'h' => (-1, 0),
                'l' => (1, 0),
                'k' => (0, -1),
                _ => (0, 1),
            };
            vs.selected = move_focus(&layout, vs.selected.as_deref(), dx, dy);
        }
        'n' => {
            vs.selected = next_human(snap, forest, vs.selected.as_deref(), card_w);
            vs.focus = Focus::Graph;
        }
        's' => vs.sidebar = Some(!vs.sidebar.unwrap_or(w >= NARROW_W)),
        'y' | 'd' | 'f' | 'o' | 'm' if in_list => {}
        _ => return Nav::Unhandled,
    }
    Nav::Handled
}

pub fn run_interactive(mut store: Option<&mut Store>) -> Result<(), String> {
    let mut tty_in = OpenOptions::new()
        .read(true)
        .open("/dev/tty")
        .map_err(|e| format!("open /dev/tty: {e}"))?;
    let mut out = io::stdout();
    let _raw = RawModeGuard::enter();
    let resize = ResizeSignal::block().map_err(|e| format!("watch SIGWINCH: {e}"))?;
    let _ = write!(out, "\x1b[?1049h\x1b[?25l");
    let _ = out.flush();

    let mut vs = ViewState {
        collapse_completed: store.is_some(),
        ..ViewState::default()
    };
    let mut jump_target: Option<String> = None;

    let result = loop {
        let snap = match &store {
            Some(s) => match s.snapshot() {
                Ok(s) => s,
                Err(e) => break Err(e),
            },
            None => demo_snapshot(),
        };
        let (w, h) = terminal_size();
        let frame = render_frame(&snap, &mut vs, w, h);
        let _ = write!(out, "\x1b[H\x1b[2J{}", frame.replace('\n', "\r\n"));
        let _ = out.flush();

        match resize.wait(&tty_in) {
            Ok(Wake::Input) => {}
            Ok(Wake::Resize) => continue,
            Err(e) => break Err(format!("wait for key: {e}")),
        }
        let key = match read_key(&mut tty_in) {
            Ok(Some(k)) => k,
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        };
        vs.status_msg = None;

        let forest = forest(&snap, vs.active_only, vs.collapse_completed);
        match navigate(key, &mut vs, &snap, &forest, w) {
            Nav::Handled => continue,
            Nav::Quit => break Ok(()),
            Nav::Unhandled => {}
        }
        match key {
            'a' => vs.active_only = !vs.active_only,
            'c' => vs.collapse_completed = !vs.collapse_completed,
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
                    vs.status_msg = match s.approve_issue(Actor::Human, &id, None) {
                        Ok(_) => {
                            let _ = ingest::notify_coordinator(s, &id, "approved");
                            Some("Approved & notified coordinator.".into())
                        }
                        Err(e) => Some(format!("Approve error: {e}")),
                    };
                } else {
                    vs.status_msg = Some("Demo mode (read-only).".into());
                }
            }
            'd' => {
                if let (Some(s), Some(id)) = (store.as_deref_mut(), vs.selected.clone()) {
                    let is_deferred = snap.issues.get(&id).is_some_and(|i| i.deferred);
                    vs.status_msg = if is_deferred {
                        match s.resume_issue(Actor::Human, &id) {
                            Ok(_) => Some("Resumed.".into()),
                            Err(e) => Some(format!("Resume error: {e}")),
                        }
                    } else {
                        match s.defer_issue(Actor::Human, &id) {
                            Ok(_) => Some("Deferred.".into()),
                            Err(e) => Some(format!("Defer error: {e}")),
                        }
                    };
                } else {
                    vs.status_msg = Some("Demo mode (read-only).".into());
                }
            }
            'o' => {
                if let Some(issue) = vs.selected.as_deref().and_then(|id| snap.issues.get(id)) {
                    vs.status_msg =
                        Some(open_artifacts(issue).unwrap_or_else(|e| format!("Open error: {e}")));
                }
            }
            'm' => {
                if let (Some(s), Some(id)) = (store.as_deref_mut(), vs.selected.clone()) {
                    let text = read_line(&mut tty_in, &mut out, "comment (empty cancels): ", h);
                    if !text.is_empty() {
                        vs.status_msg = Some(match ingest::comment(s, &id, &text) {
                            Ok(()) => "Comment sent to the agent.".into(),
                            Err(e) => format!("Comment not sent: {e}"),
                        });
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

    fn make_issue(id: &str, parent: Option<&str>, description: &str, checks: &[&str]) -> Issue {
        Issue {
            id: id.into(),
            title: format!("title-{id}"),
            description: Some(description.into()),
            requested_by: Requester::Human,
            parent_id: parent.map(Into::into),
            blocked_by: vec![],
            priority: Priority::P2,
            due_date: None,
            checks: checks
                .iter()
                .enumerate()
                .map(|(i, text)| Check {
                    id: format!("{id}#{}", i + 1),
                    description: (*text).into(),
                    gate: CheckGate::Agent,
                    outcome: None,
                    note: None,
                })
                .collect(),
            sessions: vec![],
            worktree_path: None,
            links: ExternalLinks::default(),
            pull_request_status: None,
            worktree_present: None,
            runners: BTreeMap::new(),
            deferred: false,
            started: false,
            closed: false,
            created_at: id.into(),
            updated_at: id.into(),
        }
    }

    #[test]
    fn builds_layered_2d_layout_and_tracks_offscreen_human_nodes_on_mobile_width() {
        let snap = demo_snapshot();
        let forest = forest(&snap, false, false);
        let tree = &forest.trees[forest.tree_of("d1").unwrap()];
        let layout = build_layout(&snap, &tree.ids, card_width_for(50));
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
            collapse_completed: false,
            color: false,
            ..ViewState::default()
        };
        let frame = render_frame(&snap, &mut vs, 50, 24);
        assert!(frame.contains("◀!1"), "{frame}");
        assert!(frame.contains("Cache layer design"), "{frame}");
        for line in frame.lines() {
            assert!(
                line.width() <= 50,
                "line width {} > 50: {line:?}",
                line.width()
            );
        }
    }

    fn tree_snapshot(child_counts: &[usize]) -> Snapshot {
        let mut snap = Snapshot::default();
        for (p, &n) in child_counts.iter().enumerate() {
            let pid = format!("p{p}");
            snap.issues
                .insert(pid.clone(), make_issue(&pid, None, &pid, &["done"]));
            for c in 0..n {
                let cid = format!("p{p}c{c}");
                snap.issues
                    .insert(cid.clone(), make_issue(&cid, Some(&pid), &cid, &[]));
            }
        }
        snap
    }

    #[test]
    fn tree_layout_centers_parents_and_keeps_their_edge_fans_apart() {
        let snap = tree_snapshot(&[4, 1, 0, 6, 3, 2]);
        let ids: Vec<String> = snap.issues.keys().cloned().collect();
        let layout = build_layout(&snap, &ids, card_width_for(80));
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
        let snap = demo_snapshot();
        let forest = forest(&snap, false, false);
        let mut vs = ViewState {
            selected: Some("d4".into()),
            collapse_completed: false,
            color: false,
            ..ViewState::default()
        };
        vs.selected = next_human(&snap, &forest, vs.selected.as_deref(), card_width_for(50));
        assert_eq!(vs.selected.as_deref(), Some("d2"));
        let (_, layout) = selected_tree(&snap, &forest, &mut vs, card_width_for(50));
        ensure_camera_follows(&layout, &mut vs, 50, 18);
        let off = offscreen_counts(&layout, vs.cam_x, vs.cam_y, 50, 18);
        assert_eq!(off.left_human + off.right_human, 0);
    }

    #[test]
    fn detail_view_renders_structured_sections_and_badges() {
        let snap = demo_snapshot();
        let mut vs = ViewState {
            selected: Some("d2".into()),
            detail_open: true,
            color: false,
            ..ViewState::default()
        };
        let frame = render_frame(&snap, &mut vs, 60, 26);
        assert!(frame.contains("! NEEDS HUMAN"), "{frame}");
        assert!(frame.contains("── Summary"), "{frame}");
        assert!(frame.contains("── Checks"), "{frame}");
        assert!(frame.contains("[! HUMAN  ]"), "{frame}");
        assert!(frame.contains("Choose auth method"), "{frame}");
    }

    fn detail_frame(snap: &Snapshot, selected: &str) -> String {
        let mut vs = ViewState {
            selected: Some(selected.into()),
            detail_open: true,
            collapse_completed: false,
            color: false,
            ..ViewState::default()
        };
        render_frame(snap, &mut vs, 60, 20)
    }

    #[test]
    fn detail_view_shows_criteria_on_first_screen_despite_long_description() {
        let long = "長い説明文。".repeat(150);
        let mut snap = Snapshot::default();
        snap.issues.insert(
            "top".into(),
            make_issue("top", None, &long, &["first-check", "second-check"]),
        );
        let frame = detail_frame(&snap, "top");
        assert!(frame.contains("── Checks"), "{frame}");
        assert!(frame.contains("[○ PENDING] first-check"), "{frame}");
        assert!(frame.contains("[○ PENDING] second-check"), "{frame}");
    }

    #[test]
    fn detail_view_shows_nearest_ancestor_criteria_for_sub_issue() {
        let mut snap = Snapshot::default();
        snap.issues
            .insert("top".into(), make_issue("top", None, "top", &["top-check"]));
        snap.issues
            .insert("mid".into(), make_issue("mid", Some("top"), "mid", &[]));
        snap.issues
            .insert("leaf".into(), make_issue("leaf", Some("mid"), "leaf", &[]));
        let frame = detail_frame(&snap, "leaf");
        assert!(frame.contains("── Checks (parent: title-top)"), "{frame}");
        assert!(frame.contains("[○ PENDING] top-check"), "{frame}");
        assert!(!frame.contains("(Checks)"), "{frame}");
    }

    fn top_level(id: &str, blocked_by: &[&str]) -> Issue {
        let mut issue = make_issue(id, None, id, &["pending"]);
        issue.blocked_by = blocked_by.iter().map(|b| (*b).into()).collect();
        issue
    }

    fn insert(snap: &mut Snapshot, issue: Issue) {
        snap.issues.insert(issue.id.clone(), issue);
    }

    fn tree_ids(forest: &Forest) -> Vec<Vec<String>> {
        let mut ids: Vec<Vec<String>> = forest.trees.iter().map(|t| t.ids.clone()).collect();
        ids.sort();
        ids
    }

    #[test]
    fn blocked_by_joins_top_level_issues_into_one_tree() {
        let mut snap = Snapshot::default();
        insert(&mut snap, top_level("a", &[]));
        insert(&mut snap, top_level("b", &["a"]));
        insert(&mut snap, top_level("c", &[]));
        let forest = forest(&snap, false, false);
        assert_eq!(
            tree_ids(&forest),
            vec![vec!["a".to_string(), "b".into()], vec!["c".into()]]
        );
        assert_eq!(forest.trees[forest.tree_of("b").unwrap()].root, "a");
    }

    #[test]
    fn hidden_completed_tree_leaves_the_sidebar() {
        let mut snap = Snapshot::default();
        insert(&mut snap, top_level("a", &[]));
        let mut done = top_level("z", &[]);
        done.closed = true;
        insert(&mut snap, done);
        assert_eq!(forest(&snap, false, true).trees.len(), 1);
        assert_eq!(forest(&snap, false, false).trees.len(), 2);
    }

    fn split_sidebar(frame: &str) -> (String, String) {
        let mut side = String::new();
        let mut graph = String::new();
        for line in frame.lines() {
            if let Some((l, r)) = line.split_once('│') {
                side.push_str(l);
                side.push('\n');
                graph.push_str(r);
                graph.push('\n');
            }
        }
        (side, graph)
    }

    #[test]
    fn graph_area_shows_only_the_selected_tree_and_sidebar_lists_all() {
        let mut snap = Snapshot::default();
        insert(&mut snap, top_level("a", &[]));
        insert(&mut snap, top_level("b", &["a"]));
        insert(&mut snap, top_level("c", &[]));
        insert(&mut snap, make_issue("d", Some("c"), "d", &[]));
        let mut vs = ViewState {
            selected: Some("a".into()),
            collapse_completed: false,
            color: false,
            ..ViewState::default()
        };
        let frame = render_frame(&snap, &mut vs, 100, 24);
        let (side, graph) = split_sidebar(&frame);
        assert!(
            graph.contains("title-a") && graph.contains("title-b"),
            "{frame}"
        );
        assert!(
            !graph.contains("title-c") && !graph.contains("title-d"),
            "{frame}"
        );
        assert!(
            side.contains("title-a") && side.contains("title-c"),
            "{frame}"
        );
        assert!(frame.contains("Tree:"), "{frame}");
        for line in frame.lines() {
            assert!(line.width() <= 100, "{line:?}");
        }

        let mut narrow = ViewState {
            color: false,
            collapse_completed: false,
            ..ViewState::default()
        };
        let frame = render_frame(&snap, &mut narrow, 50, 24);
        assert!(split_sidebar(&frame).0.trim().is_empty(), "{frame}");
    }

    #[test]
    fn sidebar_lists_a_lone_tree() {
        let lone = |child: bool, closed_tree: bool| {
            let mut snap = Snapshot::default();
            insert(&mut snap, top_level("a", &[]));
            if child {
                insert(&mut snap, make_issue("b", Some("a"), "b", &[]));
            }
            if closed_tree {
                let mut done = top_level("z", &[]);
                done.closed = true;
                insert(&mut snap, done);
            }
            snap
        };
        for snap in [lone(false, false), lone(true, false), lone(true, true)] {
            let mut vs = ViewState {
                color: false,
                ..ViewState::default()
            };
            let frame = render_frame(&snap, &mut vs, 100, 24);
            assert!(split_sidebar(&frame).0.contains("title-a"), "{frame}");
        }
    }

    #[test]
    fn next_human_switches_to_the_tree_holding_it() {
        let snap = demo_snapshot();
        let forest = forest(&snap, false, false);
        assert_eq!(forest.trees.len(), 2);
        let cw = card_width_for(120);
        let mut vs = ViewState {
            selected: Some("d2".into()),
            collapse_completed: false,
            color: false,
            ..ViewState::default()
        };
        let (before, _) = selected_tree(&snap, &forest, &mut vs, cw);
        vs.selected = next_human(&snap, &forest, vs.selected.as_deref(), cw);
        assert_eq!(vs.selected.as_deref(), Some("d8"));
        let (after, layout) = selected_tree(&snap, &forest, &mut vs, cw);
        assert_ne!(before, after);
        assert!(layout.nodes.iter().all(|n| n.id == "d7" || n.id == "d8"));
    }

    #[test]
    fn a_resize_before_or_during_the_wait_wakes_it_and_input_still_does() {
        let (input, mut keyboard) = io::pipe().unwrap();
        let resize = ResizeSignal::block().unwrap();
        unsafe { libc::raise(libc::SIGWINCH) };
        assert!(matches!(resize.wait(&input), Ok(Wake::Resize)));
        keyboard.write_all(b"q").unwrap();
        assert!(matches!(resize.wait(&input), Ok(Wake::Input)));
    }

    #[test]
    fn list_focus_walks_trees_and_enter_moves_focus_into_the_graph() {
        let snap = demo_snapshot();
        let forest = forest(&snap, false, false);
        let mut vs = ViewState {
            collapse_completed: false,
            color: false,
            ..ViewState::default()
        };
        let frame = render_frame(&snap, &mut vs, 120, 24);
        assert!(frame.contains("▶"), "{frame}");
        assert!(frame.contains("[Enter]Graph"), "{frame}");
        let tree = |vs: &ViewState| forest.tree_of(vs.selected.as_deref().unwrap()).unwrap();
        let start = tree(&vs);
        let press = |vs: &mut ViewState, key| navigate(key, vs, &snap, &forest, 120);

        press(&mut vs, 'j');
        assert_ne!(tree(&vs), start);
        press(&mut vs, 'k');
        assert_eq!(tree(&vs), start);
        assert_eq!(press(&mut vs, 'y'), Nav::Handled);
        assert_eq!(press(&mut vs, '\t'), Nav::Unhandled);
        assert_eq!(tree(&vs), start);

        press(&mut vs, '\r');
        assert_eq!(vs.focus, Focus::Graph);
        assert!(!vs.detail_open);
        let frame = render_frame(&snap, &mut vs, 120, 24);
        assert!(frame.contains("▷"), "{frame}");
        assert!(frame.contains("[Esc]Trees"), "{frame}");
        press(&mut vs, 'j');
        assert_eq!(tree(&vs), start);

        press(&mut vs, '\r');
        press(&mut vs, '\x1b');
        assert!(!vs.detail_open && vs.focus == Focus::Graph);
        press(&mut vs, '\x1b');
        assert_eq!(vs.focus, Focus::List);
        assert_eq!(press(&mut vs, '\x1b'), Nav::Quit);
    }

    #[test]
    fn a_hidden_sidebar_never_holds_focus() {
        let snap = demo_snapshot();
        let forest = forest(&snap, false, false);
        let mut vs = ViewState {
            color: false,
            ..ViewState::default()
        };
        render_frame(&snap, &mut vs, 50, 24);
        assert_eq!(vs.focus, Focus::Graph);
        assert_eq!(navigate('\x1b', &mut vs, &snap, &forest, 50), Nav::Quit);

        let mut vs = ViewState::default();
        render_frame(&snap, &mut vs, 120, 24);
        navigate('s', &mut vs, &snap, &forest, 120);
        render_frame(&snap, &mut vs, 120, 24);
        assert_eq!(vs.focus, Focus::Graph);
    }
}
