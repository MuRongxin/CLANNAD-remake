//! The script supplies the complete map. Only validated player snapshots unlock replay.
mod paint;
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Pick(usize, Option<usize>),
    Day(usize),
    Locate,
    Shield,
    Zoom(i32),
    Read,
}

struct Answer {
    label: String,
    taken: bool,
    child: Option<(usize, usize)>,
}

struct Exit {
    answer: Option<usize>,
    to: usize,
    visited: bool,
}

fn answer_y(j: usize, count: usize) -> f32 {
    (j as f32 - (count - 1) as f32 * 0.5) * 105.
}

struct Scene {
    message: String,
    visit: Option<usize>,
    menu_seen: bool,
    title: String,
    date: String,
    line: String,
    answers: Vec<Answer>,
    exits: Vec<Exit>,
}

impl Scene {
    fn label(&self, shield: bool) -> &str {
        if !shield || self.visit.is_some() {
            &self.title
        } else if self.answers.is_empty() {
            "未探索"
        } else {
            "未探索分支"
        }
    }
}

#[derive(Clone, Copy)]
struct Card {
    scene: usize,
    x: f32,
    width: f32,
    y: f32,
}

#[derive(Default)]
pub(in crate::ui) struct Map {
    scenes: Vec<Scene>,
    shield: bool,
    days: Vec<usize>,
    current: Option<usize>,
    path: Vec<Card>,
    selected: usize,
    answer: Option<usize>,
    last_pick: Option<(Control, Instant)>,
    zoom: i32,
    center: f32,
    target: f32,
    scale: f32,
    canvas: Rect,
    drag: Option<(f32, f32)>,
    dragged: bool,
}

impl Ui {
    pub(in crate::ui) fn open_book_timeline(&mut self) {
        let journal = &self.timeline.journal;
        let resume = journal.cursor.map(|c| c.0).or(journal.resume).or_else(|| {
            let (save, _) = persistence::read_preview(&self.resume_path()).ok()?;
            if save.version != 1 || save.story_id != self.engine.story.id || save.review {
                return None;
            }
            self.engine.node_by_id(&save.node_id)?;
            Some(save.timeline_visit?.0)
        });
        let mut map = Map {
            zoom: 100,
            scale: 1.,
            shield: self.settings.hide_spoilers,
            ..Default::default()
        };
        let Some(content) = clannad_remake::content::active() else {
            self.book.map = map;
            return;
        };
        let outline = self.director.scene_outline(&content.scene_titles);
        let primary = self.settings.text_mode.primary();
        let japanese = primary == FontTarget::Japanese;
        let mut messages = HashMap::new();
        let mut menus = HashMap::new();
        let mut dates = HashSet::new();
        for (i, stop) in outline.iter().enumerate() {
            messages.entry(stop.message).or_insert(i);
            if let Some(pc) = stop.gate {
                menus.insert(pc, i);
            }
            if dates.insert(stop.date) {
                map.days.push(i);
            }
            let node = self.engine.node_by_id(stop.message);
            let title = content
                .scene_titles
                .get(stop.message)
                .map(String::as_str)
                .or_else(|| node.and_then(|node| self.archive.scene_title(node)))
                .unwrap_or("剧情选择");
            let line = node
                .map(|node| {
                    text::resolve_names(
                        text::source_text(node, primary),
                        japanese,
                        &self.director.state.flags,
                    )
                    .replace('\n', " ")
                })
                .unwrap_or_default();
            let answers = stop
                .options
                .iter()
                .map(|o| {
                    let label = if japanese {
                        self.engine.japanese_choice(o.text_id).unwrap_or(&o.text)
                    } else {
                        &o.text
                    };
                    Answer {
                        label: label.to_owned(),
                        taken: false,
                        child: None,
                    }
                })
                .collect();
            map.scenes.push(Scene {
                message: stop.message.to_owned(),
                visit: None,
                menu_seen: false,
                title: title.to_owned(),
                date: stop.date.to_owned(),
                line,
                answers,
                exits: stop
                    .exits
                    .iter()
                    .map(|&(answer, to)| Exit {
                        answer,
                        to,
                        visited: false,
                    })
                    .collect(),
            });
        }
        for (i, stop) in outline.iter().enumerate() {
            for (variant, &(answer, to)) in stop.exits.iter().enumerate() {
                if outline[to].message == stop.message && to > i {
                    // A second menu can open without displaying a new line.
                    if let Some(j) = answer {
                        map.scenes[to].title = map.scenes[i].answers[j].label.clone();
                    } else if stop.exits.len() > 1 {
                        map.scenes[to].title = format!("{} · {}", map.scenes[i].title, variant + 1);
                    }
                }
            }
        }

        // Multiple histories can reach one scene. Prefer the current ancestry
        // for replay. A chosen answer retains its own exact child bookmark.
        let mut ancestry = HashMap::new();
        let mut parent = resume;
        while let Some(id) = parent
            && !ancestry.contains_key(&id)
        {
            ancestry.insert(id, std::cmp::Reverse(ancestry.len()));
            parent = journal
                .by_id
                .get(&id)
                .and_then(|&v| journal.visits[v].parent);
        }
        let mut check = self.director.clone();
        let mut visits = HashMap::new();
        let mut order = Vec::new();
        for (index, v) in journal.visits.iter().enumerate() {
            if self.engine.node_by_id(&v.message).is_none()
                || check.restore(v.stage.clone(), &v.message).is_err()
            {
                continue;
            }
            let options = check.choice_options();
            if !options.iter().map(|o| &o.text).eq(&v.options) {
                continue;
            }
            let menu = !options.is_empty();
            let Some(&i) = (if menu {
                menus.get(&check.cursor())
            } else {
                messages.get(v.message.as_str())
            }) else {
                continue;
            };
            if resume == Some(v.id) {
                map.current = Some(i);
            }
            visits.insert(v.id, i);
            order.push(((menu, ancestry.get(&v.id).copied(), v.id), index, i));
        }
        order.sort_unstable();
        for ((menu, _, _), index, i) in order {
            let v = &journal.visits[index];
            let row = &mut map.scenes[i];
            row.visit = Some(index);
            if let Some(node) = self.engine.node_by_id(&v.message) {
                row.line = text::resolve_names(
                    text::source_text(node, primary),
                    japanese,
                    &v.stage.state.flags,
                )
                .replace('\n', " ");
            }
            if menu {
                row.menu_seen = true;
                for (j, answer) in row.answers.iter_mut().enumerate() {
                    answer.taken |= v.chosen.contains(&j);
                }
            }
            let Some(&from) = v.parent.and_then(|key| visits.get(&key)) else {
                continue;
            };
            let source = &mut map.scenes[from];
            if let Some(edge) = source
                .exits
                .iter_mut()
                .find(|e| e.answer == v.option && e.to == i)
            {
                edge.visited = true;
                if let Some(j) = v.option {
                    source.answers[j].child = Some((i, index));
                    source.answers[j].taken = true;
                }
            }
        }
        for (stop, row) in outline.iter().zip(&mut map.scenes) {
            if let Some(index) = row.visit
                && row.menu_seen
            {
                let flags = &journal.visits[index].stage.state.flags;
                for (answer, opt) in row.answers.iter_mut().zip(stop.options) {
                    answer.label.push_str(opt.level_suffix(flags));
                }
            }
        }
        map.selected = map.current.unwrap_or_default();
        map.reflow();
        map.focus();
        map.center = map.target;
        self.book.map = map;
    }

    pub(in crate::ui) fn book_map_control(&mut self, control: Control) {
        if self.view != View::BookTimeline {
            return;
        }
        let map = &mut self.book.map;
        let last = map.last_pick.take();
        match control {
            Control::Pick(i, option) => {
                let Some(row) = map.scenes.get(i) else {
                    return;
                };
                if option.is_some_and(|j| j >= row.answers.len()) {
                    return;
                }
                map.selected = i;
                map.answer = option;
                if !last.is_some_and(|(c, t)| c == control && t.elapsed().as_millis() < 400) {
                    map.last_pick = Some((control, Instant::now()));
                    map.ensure_visible();
                    return;
                }
            }
            Control::Read => {}
            Control::Shield => {
                map.shield = !map.shield;
                self.settings.hide_spoilers = map.shield;
                self.save_settings();
                return;
            }
            Control::Zoom(step) => {
                map.zoom(step, None);
                return;
            }
            Control::Locate => {
                map.jump(map.current.unwrap_or_default());
                return;
            }
            Control::Day(d) => {
                if let Some(&i) = map.days.get(d) {
                    map.jump(i);
                }
                return;
            }
        }
        if let Some(visit) = map
            .bookmark()
            .and_then(|i| self.timeline.journal.visits.get(i))
        {
            self.resume_visit(visit.id);
        }
    }

    pub(super) fn book_map_key(&mut self, key: &Key) -> Option<Signal> {
        use NamedKey::{
            ArrowDown, ArrowLeft, ArrowRight, ArrowUp, End, Enter, Escape, Home, PageDown, PageUp,
            Space,
        };
        let map = &self.book.map;
        let action = match key {
            Key::Named(Escape) => Action::Back,
            Key::Named(Enter | Space) if map.path.is_empty() && self.previous == View::Title => {
                Action::Start(false)
            }
            Key::Named(Enter | Space) if map.path.is_empty() => Action::Back,
            Key::Named(Enter | Space) => Action::BookMap(Control::Read),
            Key::Named(PageUp | PageDown) => {
                let d = map
                    .day()
                    .saturating_add_signed(if *key == Key::Named(PageUp) { -1 } else { 1 });
                Action::BookMap(Control::Day(d))
            }
            Key::Named(ArrowLeft | ArrowRight | ArrowUp | ArrowDown | Home | End)
                if !map.path.is_empty() =>
            {
                let n = map.scenes[map.selected].answers.len();
                if n > 0 && matches!(key, Key::Named(ArrowUp | ArrowDown)) {
                    let j = match (key, map.answer) {
                        (Key::Named(ArrowUp), Some(j)) => (j + n - 1) % n,
                        (Key::Named(ArrowUp), None) => n - 1,
                        (_, Some(j)) => (j + 1) % n,
                        _ => 0,
                    };
                    Action::BookMap(Control::Pick(map.selected, Some(j)))
                } else {
                    let i = map.selected;
                    let j = match key {
                        Key::Named(ArrowLeft | ArrowUp) => i.saturating_sub(1),
                        Key::Named(ArrowRight) if map.answer.is_some() => {
                            let row = &map.scenes[i];
                            let mut exits = row.exits.iter().filter(|e| e.answer == map.answer);
                            // Do not guess a conditional destination.
                            match (exits.next(), exits.next()) {
                                (Some(edge), None) => edge.to,
                                _ => i,
                            }
                        }
                        Key::Named(Home) => 0,
                        Key::Named(End) => map.path.len() - 1,
                        _ => (i + 1).min(map.path.len() - 1),
                    };
                    Action::BookMap(Control::Pick(map.path[j].scene, None))
                }
            }
            Key::Character(c) if c == "+" || c == "=" => Action::BookMap(Control::Zoom(1)),
            Key::Character(c) if c == "-" => Action::BookMap(Control::Zoom(-1)),
            _ => return None,
        };
        // Repeated key events at an endpoint are not pointer double-clicks.
        self.book.map.last_pick = None;
        let move_focus = matches!(action, Action::BookMap(Control::Pick(..)));
        let signal = self.perform(action);
        if move_focus {
            self.book.map.focus();
        }
        self.book.map.last_pick = None;
        Some(signal)
    }
}

impl Map {
    fn destination(&self) -> usize {
        self.answer
            .and_then(|j| self.scenes[self.selected].answers[j].child)
            .map_or(self.selected, |(i, _)| i)
    }

    fn bookmark(&self) -> Option<usize> {
        let row = self.scenes.get(self.selected)?;
        if let Some(j) = self.answer {
            if !row.menu_seen {
                return None;
            }
            if let Some((_, visit)) = row.answers[j].child {
                return Some(visit);
            }
        }
        row.visit
    }

    fn day(&self) -> usize {
        self.days
            .iter()
            .position(|&i| self.scenes[i].date == self.scenes[self.selected].date)
            .unwrap_or_default()
    }

    // Only stack short parallel replies when all of them lead to the
    // same next scene. Longer branches keep their full set of cards.
    fn parallel(&self, i: usize) -> usize {
        let row = &self.scenes[i];
        let n = row.answers.len();
        if !(2..=3).contains(&n) || row.exits.len() != n || i + n + 1 >= self.scenes.len() {
            return 0;
        }
        for (j, e) in row.exits.iter().enumerate() {
            let dest = &self.scenes[e.to];
            if e.answer != Some(j)
                || e.to != i + j + 1
                || !dest.answers.is_empty()
                || dest.exits.len() != 1
                || dest.exits[0].to != i + n + 1
                || dest.date != row.date
            {
                return 0;
            }
        }
        n
    }

    fn reflow(&mut self) {
        self.path.clear();
        let mut x = 0.;
        let mut i = 0;
        while i < self.scenes.len() {
            let row = &self.scenes[i];
            let width = if self.current == Some(i) { 224. } else { 184. };
            self.path.push(Card {
                scene: i,
                x: x + width / 2.,
                width,
                y: 0.,
            });
            x += width + if row.answers.is_empty() { 58. } else { 356. };
            let n = self.parallel(i);
            if n > 0 {
                for j in 0..n {
                    self.path.push(Card {
                        scene: i + j + 1,
                        x: x + 60.,
                        width: 120.,
                        y: answer_y(j, n) - 12.,
                    });
                }
                x += 188.;
            }
            i += 1 + n;
        }
    }

    fn jump(&mut self, i: usize) {
        if self.scenes.is_empty() {
            return;
        }
        self.selected = i;
        self.answer = None;
        self.focus();
    }
    fn extent(&self) -> f32 {
        self.path.last().map_or(0., |c| {
            c.x + c.width / 2.
                + if self.scenes[c.scene].answers.is_empty() {
                    0.
                } else {
                    286.
                }
        })
    }
    fn limit(&self, x: f32) -> f32 {
        let total = self.extent();
        let half = (self.canvas[2] * 0.5 / self.scale - 28.)
            .max(0.)
            .min(total / 2.);
        x.clamp(half, total - half)
    }
    fn selected_position(&self) -> Option<f32> {
        let c = self.path.get(self.selected)?;
        Some(if self.answer.is_some() {
            c.x + c.width / 2. + 178.
        } else {
            c.x
        })
    }

    // A first click must leave its target under the pointer for a double click.
    fn ensure_visible(&mut self) {
        if let Some(x) = self.selected_position() {
            let edge = (self.canvas[2] / self.scale / 2. - 129.).max(0.);
            self.target = self.limit(self.center.clamp(x - edge, x + edge));
        }
    }

    fn follow(&mut self) {
        let Some(x) = self.selected_position() else {
            return;
        };
        if (x - self.center).abs() > self.canvas[2] / self.scale / 2. - 48.
            && let Some(c) = self.path.iter().min_by(|a, b| {
                (a.x - self.center)
                    .abs()
                    .total_cmp(&(b.x - self.center).abs())
            })
        {
            self.selected = c.scene;
            self.answer = None;
        }
    }

    fn focus(&mut self) {
        if let Some(c) = self.path.get(self.selected) {
            let offset = if self.answer.is_some() {
                c.width / 2. + 178.
            } else if !self.scenes[c.scene].answers.is_empty() {
                116.
            } else {
                0.
            };
            self.target = self.limit(c.x + offset);
        }
    }
    pub(in crate::ui) fn tick(&mut self, delta: u64, animated: bool) {
        let gap = self.target - self.center;
        if !animated || gap.abs() < 0.1 || gap.abs() > self.canvas[2] / self.scale {
            self.center = self.target;
        } else {
            self.center += gap * (1. - (-(delta as f32) / 85.).exp());
        }
    }
    pub(in crate::ui) fn zoom(&mut self, step: i32, cursor: Option<f32>) {
        let z = if step == 0 {
            100
        } else {
            (self.zoom + step * 10).clamp(65, 135)
        };
        let delta = cursor.map_or(0., |x| x - self.canvas[0] - self.canvas[2] / 2.);
        let anchor = self.center + delta / self.scale;
        self.scale *= z as f32 / self.zoom as f32;
        self.zoom = z;
        self.center = self.limit(anchor - delta / self.scale);
        self.target = self.center;
        self.last_pick = None;
        self.follow();
    }
    pub(in crate::ui) fn press(&mut self, p: (f32, f32)) {
        self.drag = contains(self.canvas, p).then_some((p.0, self.center));
        self.dragged = false;
    }
    pub(super) fn motion(&mut self, p: (f32, f32)) {
        if p == (-1., -1.) {
            return;
        }
        if let Some((x, start)) = self.drag
            && (self.dragged || (p.0 - x).abs() > 5.)
        {
            self.dragged = true;
            self.last_pick = None;
            self.center = self.limit(start + (x - p.0) / self.scale);
            self.target = self.center;
            self.follow();
        }
    }
    pub(in crate::ui) fn release(&mut self) -> bool {
        self.drag = None;
        std::mem::take(&mut self.dragged)
    }
}
