use std::collections::{HashMap, HashSet};

use nsh_base::dock::{DockAreaLayout, DockLayout, DockNode, PaneTree, PanelId, RootKind};
use nsh_core::prelude::*;

const MAX_HISTORY_ENTRIES: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Charts,
    Imported,
    Playlist(String),
    AllSongs,
    Search(
        String,
        crate::features::catalog::types::Target,
        Box<crate::features::catalog::types::Filters>,
    ),
    Artist(String),
    Release(String),
    ReleaseGroup(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: u64,
    pub route: Route,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabHistory {
    pub entries: Vec<HistoryEntry>,
    pub cursor: usize,
}

impl TabHistory {
    pub fn new(id: u64, route: Route) -> Self {
        Self {
            entries: vec![HistoryEntry { id, route }],
            cursor: 0,
        }
    }

    pub fn current(&self) -> &Route {
        &self.entries[self.cursor].route
    }

    pub fn visible_stack(&self) -> &[HistoryEntry] {
        &self.entries[..=self.cursor]
    }

    pub fn can_go_back(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.cursor + 1 < self.entries.len()
    }

    pub fn push(&mut self, id: u64, route: Route) -> bool {
        if self.current() == &route {
            return false;
        }
        self.entries.truncate(self.cursor + 1);
        self.entries.push(HistoryEntry { id, route });
        self.cursor = self.entries.len() - 1;
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            let overflow = self.entries.len() - MAX_HISTORY_ENTRIES;
            self.entries.drain(0..overflow);
            self.cursor -= overflow;
        }
        true
    }

    pub fn go_back(&mut self) -> bool {
        if self.can_go_back() {
            self.cursor -= 1;
            true
        } else {
            false
        }
    }

    pub fn go_forward(&mut self) -> bool {
        if self.can_go_forward() {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    pub fn dismiss_entry(&mut self, index: usize) -> bool {
        if index > 0 && self.cursor >= index {
            self.cursor = index - 1;
            true
        } else {
            false
        }
    }

    pub fn open_or_pop_to(&mut self, id: u64, route: Route) -> bool {
        if self.cursor > 0 && self.entries[self.cursor - 1].route == route {
            self.cursor -= 1;
            true
        } else {
            self.push(id, route)
        }
    }
}

#[derive(Clone)]
pub struct TabManager {
    next_id: u64,
    next_entry_id: u64,
    pub layout: DockAreaLayout,
    pub histories: HashMap<SharedString, TabHistory>,
    pub active_tab: SharedString,
    pub route_titles: HashMap<Route, SharedString>,
}

impl Default for TabManager {
    fn default() -> Self {
        let initial_id = SharedString::from("tab-1");
        let layout =
            DockAreaLayout::new(DockLayout::tabs().panel(initial_id.clone())).normalized();
        let mut histories = HashMap::new();
        histories.insert(initial_id.clone(), TabHistory::new(1, Route::Home));
        Self {
            next_id: 2,
            next_entry_id: 2,
            layout,
            histories,
            active_tab: initial_id,
            route_titles: HashMap::new(),
        }
    }
}

impl TabManager {
    fn alloc_id(&mut self) -> SharedString {
        let id = SharedString::from(format!("tab-{}", self.next_id));
        self.next_id += 1;
        id
    }

    fn alloc_entry_id(&mut self) -> u64 {
        let id = self.next_entry_id;
        self.next_entry_id += 1;
        id
    }

    fn insert_tab(&mut self, id: SharedString, initial_route: Route, group_id: Option<u64>) {
        let entry_id = self.alloc_entry_id();
        self.histories
            .insert(id.clone(), TabHistory::new(entry_id, initial_route));
        let panel = PanelId::from(id.clone());
        let inserted = if let Some(gid) = group_id {
            insert_panel_in_group(&mut self.layout.center, gid, panel.clone())
        } else {
            insert_panel_beside(&mut self.layout.center, &self.active_tab, panel.clone())
        };
        if !inserted && !insert_panel_in_first_group(&mut self.layout.center, panel.clone()) {
            self.layout.center = DockLayout::tabs().panel(panel).into();
        }
        self.layout = self.layout.normalized();
        self.active_tab = id;
    }

    fn ensure_valid_active_tab(&mut self) {
        if contains_panel(&self.layout.center, &self.active_tab) {
            return;
        }
        if let Some(first) = first_active_panel(&self.layout.center) {
            self.active_tab = first;
            return;
        }
        let id = self.alloc_id();
        let entry_id = self.alloc_entry_id();
        self.histories
            .insert(id.clone(), TabHistory::new(entry_id, Route::Home));
        self.layout = DockAreaLayout::new(DockLayout::tabs().panel(id.clone())).normalized();
        self.active_tab = id;
    }

    fn title_for(&self, tab_id: &str) -> SharedString {
        let current = self.histories.get(tab_id).map(TabHistory::current);
        match current {
            None | Some(Route::Home) => SharedString::from("Home"),
            Some(Route::Charts) => SharedString::from("Charts"),
            Some(Route::Imported) => SharedString::from("Imported"),
            Some(Route::AllSongs) => SharedString::from("All songs"),
            Some(route @ Route::Playlist(_)) => self
                .route_titles
                .get(route)
                .cloned()
                .unwrap_or_else(|| SharedString::from("Playlist")),
            Some(Route::Search(query, target, _)) => {
                let query = query.trim();
                let prefix = match target {
                    crate::features::catalog::types::Target::All => "Search",
                    crate::features::catalog::types::Target::Artist => "Artists",
                    crate::features::catalog::types::Target::Release => "Releases",
                    crate::features::catalog::types::Target::Recording => "Tracks",
                };
                if query.is_empty() {
                    SharedString::from(prefix)
                } else {
                    SharedString::from(format!("{prefix}: {query}"))
                }
            }
            Some(route @ Route::Artist(_)) => self
                .route_titles
                .get(route)
                .cloned()
                .unwrap_or_else(|| SharedString::from("Artist")),
            Some(route @ (Route::Release(_) | Route::ReleaseGroup(_))) => self
                .route_titles
                .get(route)
                .cloned()
                .unwrap_or_else(|| SharedString::from("Release")),
        }
    }

    fn open_or_pop_to_active(&mut self, route: Route) {
        let active = self.active_tab.clone();
        if self
            .histories
            .get(&active)
            .is_some_and(|h| h.current() == &route)
        {
            return;
        }
        let entry_id = self.alloc_entry_id();
        match self.histories.get_mut(&active) {
            Some(history) => {
                history.open_or_pop_to(entry_id, route);
            }
            None => {
                self.histories
                    .insert(active, TabHistory::new(entry_id, route));
            }
        }
    }
}

fn collect_panels(node: &DockNode, out: &mut Vec<SharedString>) {
    match node {
        DockNode::Split { children, .. } => {
            for child in children {
                collect_panels(child, out);
            }
        }
        DockNode::Tabs { panels, .. } => {
            for panel in panels {
                out.push(panel.key().clone());
            }
        }
    }
}

fn contains_panel(node: &DockNode, id: &str) -> bool {
    match node {
        DockNode::Split { children, .. } => children.iter().any(|c| contains_panel(c, id)),
        DockNode::Tabs { panels, .. } => panels.iter().any(|p| p.as_str() == id),
    }
}

fn first_active_panel(node: &DockNode) -> Option<SharedString> {
    match node {
        DockNode::Split { children, .. } => children.iter().find_map(first_active_panel),
        DockNode::Tabs {
            panels,
            active_index,
            ..
        } => panels
            .get(*active_index)
            .or_else(|| panels.first())
            .map(|p| p.key().clone()),
    }
}

fn insert_panel_in_group(node: &mut DockNode, group_id: u64, panel: PanelId) -> bool {
    match node {
        DockNode::Split { children, .. } => children
            .iter_mut()
            .any(|c| insert_panel_in_group(c, group_id, panel.clone())),
        DockNode::Tabs {
            id,
            panels,
            active_index,
        } => {
            if id.map(|n| n.as_u64()) == Some(group_id) {
                panels.push(panel);
                *active_index = panels.len() - 1;
                true
            } else {
                false
            }
        }
    }
}

fn insert_panel_beside(node: &mut DockNode, target_id: &str, panel: PanelId) -> bool {
    match node {
        DockNode::Split { children, .. } => children
            .iter_mut()
            .any(|c| insert_panel_beside(c, target_id, panel.clone())),
        DockNode::Tabs {
            panels,
            active_index,
            ..
        } => {
            if panels.iter().any(|p| p.as_str() == target_id) {
                panels.push(panel);
                *active_index = panels.len() - 1;
                true
            } else {
                false
            }
        }
    }
}

fn insert_panel_in_first_group(node: &mut DockNode, panel: PanelId) -> bool {
    match node {
        DockNode::Split { children, .. } => children
            .iter_mut()
            .any(|c| insert_panel_in_first_group(c, panel.clone())),
        DockNode::Tabs {
            panels,
            active_index,
            ..
        } => {
            panels.push(panel);
            *active_index = panels.len() - 1;
            true
        }
    }
}

fn activate_panel_in_node(node: &mut DockNode, target_id: &str) -> bool {
    match node {
        DockNode::Split { children, .. } => children
            .iter_mut()
            .any(|c| activate_panel_in_node(c, target_id)),
        DockNode::Tabs {
            panels,
            active_index,
            ..
        } => {
            if let Some(pos) = panels.iter().position(|p| p.as_str() == target_id) {
                *active_index = pos;
                true
            } else {
                false
            }
        }
    }
}

pub fn manager() -> Signal<TabManager> {
    global::<TabManager>()
}

pub fn dock_layout() -> DockAreaLayout {
    manager().with(|m| m.layout.clone())
}

pub fn apply_dock_layout(layout: DockAreaLayout) {
    manager().update(|m| {
        m.layout = layout;
        let mut live = Vec::new();
        collect_panels(&m.layout.center, &mut live);
        let live_set: HashSet<&str> = live.iter().map(AsRef::as_ref).collect();
        m.histories.retain(|id, _| live_set.contains(id.as_ref()));
        m.ensure_valid_active_tab();
    });
}

pub fn set_active_tab(id: &str) {
    let should_update = manager().with_untracked(|m| {
        m.active_tab.as_ref() != id && contains_panel(&m.layout.center, id)
    });
    if should_update {
        let target = SharedString::from(id.to_owned());
        manager().update(|m| {
            m.active_tab = target;
        });
    }
}

pub fn active_tab_id() -> SharedString {
    manager().with(|m| m.active_tab.clone())
}

pub fn select_tab(id: &str) {
    let target = manager().with_untracked(|m| {
        contains_panel(&m.layout.center, id).then(|| SharedString::from(id.to_owned()))
    });
    if let Some(target) = target {
        manager().update(|m| {
            activate_panel_in_node(&mut m.layout.center, &target);
            m.active_tab = target;
        });
    }
}

pub fn active_is_home() -> bool {
    manager().with(|m| {
        m.histories
            .get(&m.active_tab)
            .is_none_or(|history| *history.current() == Route::Home)
    })
}

pub fn active_route_is(route: &Route) -> bool {
    manager().with(|m| {
        m.histories
            .get(&m.active_tab)
            .is_some_and(|history| history.current() == route)
    })
}

pub fn tab_stack(tab_id: &str) -> Vec<HistoryEntry> {
    manager().with(|m| {
        m.histories
            .get(tab_id)
            .map(|history| history.visible_stack().to_vec())
            .unwrap_or_default()
    })
}

pub fn can_go_back_in(tab_id: &str) -> bool {
    manager().with(|m| m.histories.get(tab_id).is_some_and(TabHistory::can_go_back))
}

pub fn can_go_back() -> bool {
    manager().with(|m| {
        m.histories
            .get(&m.active_tab)
            .is_some_and(TabHistory::can_go_back)
    })
}

pub fn can_go_forward() -> bool {
    manager().with(|m| {
        m.histories
            .get(&m.active_tab)
            .is_some_and(TabHistory::can_go_forward)
    })
}

pub fn go_back_in(tab_id: &str) {
    let can_back = manager().with_untracked(|m| {
        m.histories
            .get(tab_id)
            .is_some_and(TabHistory::can_go_back)
    });
    if can_back {
        manager().update(|m| {
            if let Some(history) = m.histories.get_mut(tab_id) {
                history.go_back();
            }
        });
    }
}

pub fn go_back() {
    let active = manager().with_untracked(|m| m.active_tab.clone());
    go_back_in(&active);
}

pub fn go_forward() {
    let can_forward = manager().with_untracked(|m| {
        m.histories
            .get(&m.active_tab)
            .is_some_and(TabHistory::can_go_forward)
    });
    if can_forward {
        manager().update(|m| {
            let active = m.active_tab.clone();
            if let Some(history) = m.histories.get_mut(&active) {
                history.go_forward();
            }
        });
    }
}

pub fn tab_title(tab_id: &str) -> SharedString {
    manager().with(|m| m.title_for(tab_id))
}

pub fn set_route_title(route: Route, title: impl Into<SharedString>) {
    let title = title.into();
    if title.trim().is_empty() {
        return;
    }
    let unchanged = manager().with_untracked(|m| m.route_titles.get(&route) == Some(&title));
    if unchanged {
        return;
    }
    manager().update(|m| {
        m.route_titles.insert(route, title);
    });
}

pub fn open(route: Route) {
    let already_current = manager().with_untracked(|m| {
        m.histories
            .get(&m.active_tab)
            .is_some_and(|history| history.current() == &route)
    });
    if already_current {
        return;
    }
    manager().update(|m| {
        let active = m.active_tab.clone();
        let entry_id = m.alloc_entry_id();
        match m.histories.get_mut(&active) {
            Some(history) => {
                history.push(entry_id, route);
            }
            None => {
                m.histories
                    .insert(active, TabHistory::new(entry_id, route));
            }
        }
    });
}

pub fn open_in_new_tab(route: Route) {
    manager().update(|m| {
        let id = m.alloc_id();
        m.insert_tab(id, route, None);
    });
}

pub fn open_route(route: Route, in_new_tab: bool) {
    if in_new_tab {
        open_in_new_tab(route);
    } else {
        open(route);
    }
}

/// Navigates to `route`, stepping back one entry instead if `route` is
/// immediately beneath the current entry in the active tab's history.
pub fn open_or_pop_to(route: Route) {
    let already_current = manager().with_untracked(|m| {
        m.histories
            .get(&m.active_tab)
            .is_some_and(|history| history.current() == &route)
    });
    if already_current {
        return;
    }
    manager().update(|m| m.open_or_pop_to_active(route));
}

pub fn new_tab() {
    manager().update(|m| {
        let id = m.alloc_id();
        m.insert_tab(id, Route::Home, None);
    });
}

pub fn new_tab_in_group(group_id: u64) {
    manager().update(|m| {
        let id = m.alloc_id();
        m.insert_tab(id, Route::Home, Some(group_id));
    });
}

pub fn close_tab(id: &str) {
    manager().update(|m| {
        let mut all = Vec::new();
        collect_panels(&m.layout.center, &mut all);
        if all.len() <= 1 {
            if let Some(only) = all.first().cloned() {
                let entry_id = m.alloc_entry_id();
                m.histories
                    .insert(only.clone(), TabHistory::new(entry_id, Route::Home));
                m.active_tab = only;
            }
            return;
        }
        if !contains_panel(&m.layout.center, id) {
            return;
        }
        let mut tree = PaneTree::from_node(&m.layout.center, RootKind::Split);
        tree.remove_panel(id);
        m.layout.center = tree.to_node();
        m.histories.remove(id);
        m.ensure_valid_active_tab();
    });
}

pub fn close_active_tab() {
    let active = manager().with_untracked(|m| m.active_tab.clone());
    close_tab(&active);
}

pub fn select_tab_index(index: usize) {
    let next_id = manager().with_untracked(|m| {
        let mut ids = Vec::new();
        collect_panels(&m.layout.center, &mut ids);
        if ids.is_empty() {
            return None;
        }
        let target = if index >= 8 {
            ids.len() - 1
        } else {
            index.min(ids.len() - 1)
        };
        Some(ids[target].clone())
    });
    if let Some(next_id) = next_id {
        select_tab(&next_id);
    }
}

pub fn step_tab(delta: isize) {
    let next_id = manager().with_untracked(|m| {
        let mut ids = Vec::new();
        collect_panels(&m.layout.center, &mut ids);
        if ids.len() <= 1 {
            return None;
        }
        let current = ids
            .iter()
            .position(|id| *id == m.active_tab)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(ids.len() as isize) as usize;
        Some(ids[next].clone())
    });
    if let Some(next_id) = next_id {
        select_tab(&next_id);
    }
}

pub fn dismiss_tab_entry(tab_id: &str, index: usize) {
    let needs_dismiss = manager().with_untracked(|m| {
        m.histories
            .get(tab_id)
            .is_some_and(|history| index > 0 && history.cursor >= index)
    });
    if needs_dismiss {
        manager().update(|m| {
            if let Some(history) = m.histories.get_mut(tab_id) {
                history.dismiss_entry(index);
            }
        });
    }
}

pub fn home() {
    open(Route::Home);
}

pub fn home_in_new_tab() {
    new_tab();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_layout_add_select_and_close_tabs() {
        let mut m = TabManager::default();
        let id2 = m.alloc_id();
        m.insert_tab(id2.clone(), Route::Charts, None);
        let mut ids = Vec::new();
        collect_panels(&m.layout.center, &mut ids);
        assert_eq!(ids.len(), 2);
        assert_eq!(m.active_tab, id2);
        assert!(!m.histories.get(&id2).unwrap().can_go_back());

        let mut tree = PaneTree::from_node(&m.layout.center, RootKind::Split);
        tree.remove_panel(id2.as_ref());
        m.layout.center = tree.to_node();
        m.histories.remove(&id2);
        m.ensure_valid_active_tab();

        ids.clear();
        collect_panels(&m.layout.center, &mut ids);
        assert_eq!(ids, vec![SharedString::from("tab-1")]);
        assert_eq!(m.active_tab, SharedString::from("tab-1"));
    }

    #[test]
    fn insert_tab_targets_specific_split_group() {
        let layout = DockAreaLayout::new(
            DockLayout::h_split()
                .child(DockLayout::tabs().panel("tab-1"), None)
                .child(DockLayout::tabs().panel("tab-2"), None),
        )
        .normalized();
        let right_group = match &layout.center {
            DockNode::Split { children, .. } => children[1].id().unwrap().as_u64(),
            _ => panic!("expected split root"),
        };

        let mut m = TabManager {
            next_id: 3,
            next_entry_id: 3,
            layout,
            histories: HashMap::from([
                (
                    SharedString::from("tab-1"),
                    TabHistory::new(1, Route::Home),
                ),
                (
                    SharedString::from("tab-2"),
                    TabHistory::new(2, Route::Home),
                ),
            ]),
            active_tab: SharedString::from("tab-1"),
            route_titles: HashMap::new(),
        };

        let id3 = m.alloc_id();
        m.insert_tab(id3.clone(), Route::Home, Some(right_group));

        let mut ids = Vec::new();
        collect_panels(&m.layout.center, &mut ids);
        assert_eq!(
            ids,
            vec![
                SharedString::from("tab-1"),
                SharedString::from("tab-2"),
                id3.clone()
            ]
        );
        assert_eq!(m.active_tab, id3);
    }

    #[test]
    fn tab_title_labels_single_target_search_routes() {
        use crate::features::catalog::types::Target;

        let title_for = |route: Route| {
            let mut m = TabManager::default();
            m.histories
                .insert(SharedString::from("tab-1"), TabHistory::new(1, route));
            m.title_for("tab-1")
        };

        assert_eq!(title_for(Route::Home), "Home");
        assert_eq!(title_for(Route::Imported), "Imported");
        assert_eq!(title_for(Route::AllSongs), "All songs");
        assert_eq!(title_for(Route::Playlist("p1".into())), "Playlist");
        assert_eq!(
            title_for(Route::Search("radiohead".into(), Target::All, Box::default())),
            "Search: radiohead"
        );
        assert_eq!(
            title_for(Route::Search(
                "radiohead".into(),
                Target::Artist,
                Box::default()
            )),
            "Artists: radiohead"
        );
        assert_eq!(
            title_for(Route::Search("".into(), Target::Release, Box::default())),
            "Releases"
        );
        assert_eq!(
            title_for(Route::Search(
                "creep".into(),
                Target::Recording,
                Box::default()
            )),
            "Tracks: creep"
        );
    }

    #[test]
    fn open_or_pop_to_pops_when_target_is_immediately_under_top() {
        use crate::features::catalog::types::Target;

        let all = Route::Search("radiohead".into(), Target::All, Box::default());
        let artists = Route::Search("radiohead".into(), Target::Artist, Box::default());

        let mut m = TabManager::default();
        {
            let h = m.histories.get_mut("tab-1").unwrap();
            h.push(2, all.clone());
            h.push(3, artists.clone());
        }
        m.open_or_pop_to_active(all.clone());
        let h = m.histories.get("tab-1").unwrap();
        assert_eq!(h.current(), &all);
        assert_eq!(h.cursor, 1);
        assert!(h.can_go_forward());

        // When not immediately below, pushes the target route instead.
        let mut m2 = TabManager::default();
        m2.histories
            .insert(SharedString::from("tab-1"), TabHistory::new(1, artists.clone()));
        m2.open_or_pop_to_active(all.clone());
        let h2 = m2.histories.get("tab-1").unwrap();
        assert_eq!(h2.entries.len(), 2);
        assert_eq!(h2.current(), &all);
    }

    #[test]
    fn history_back_forward_and_visible_stack_slicing() {
        let mut h = TabHistory::new(1, Route::Home);
        assert!(!h.can_go_back());
        assert!(!h.can_go_forward());
        assert_eq!(h.visible_stack().len(), 1);

        assert!(h.push(2, Route::Charts));
        assert!(h.push(3, Route::Artist("a1".into())));
        assert!(h.can_go_back());
        assert!(!h.can_go_forward());
        assert_eq!(h.visible_stack().len(), 3);

        assert!(h.go_back());
        assert_eq!(h.current(), &Route::Charts);
        assert!(h.can_go_back());
        assert!(h.can_go_forward());
        assert_eq!(h.visible_stack().len(), 2);

        assert!(h.go_back());
        assert_eq!(h.current(), &Route::Home);
        assert!(!h.can_go_back());
        assert!(h.can_go_forward());
        assert!(!h.go_back());

        assert!(h.go_forward());
        assert_eq!(h.current(), &Route::Charts);
        assert!(h.go_forward());
        assert_eq!(h.current(), &Route::Artist("a1".into()));
        assert!(!h.go_forward());
    }

    #[test]
    fn push_while_back_truncates_forward_entries_and_dedups_current() {
        let mut h = TabHistory::new(1, Route::Home);
        h.push(2, Route::Charts);
        h.push(3, Route::Artist("a1".into()));
        h.go_back();
        assert_eq!(h.current(), &Route::Charts);

        // Navigating to the current route is a no-op and keeps forward history.
        assert!(!h.push(4, Route::Charts));
        assert!(h.can_go_forward());

        // Navigating to a new route truncates forward entries.
        assert!(h.push(5, Route::Release("r1".into())));
        assert!(!h.can_go_forward());
        assert_eq!(h.entries.len(), 3);
        assert_eq!(h.current(), &Route::Release("r1".into()));
    }

    #[test]
    fn home_pushes_onto_history_and_is_noop_when_already_home() {
        let mut h = TabHistory::new(1, Route::Home);
        assert!(!h.push(2, Route::Home));
        assert_eq!(h.entries.len(), 1);

        assert!(h.push(3, Route::Artist("a1".into())));
        assert!(h.push(4, Route::Home));
        assert_eq!(h.entries.len(), 3);
        assert_eq!(h.current(), &Route::Home);
        assert!(h.go_back());
        assert_eq!(h.current(), &Route::Artist("a1".into()));
    }

    #[test]
    fn dismiss_entry_preserves_forward_history_and_ignores_root() {
        let mut h = TabHistory::new(1, Route::Home);
        h.push(2, Route::Charts);
        h.push(3, Route::Artist("a1".into()));

        assert!(!h.dismiss_entry(0));
        assert_eq!(h.cursor, 2);

        assert!(h.dismiss_entry(2));
        assert_eq!(h.cursor, 1);
        assert_eq!(h.current(), &Route::Charts);
        assert!(h.can_go_forward());

        // Already below dismissed index -> no-op.
        assert!(!h.dismiss_entry(2));
    }

    #[test]
    fn history_caps_at_max_entries_keeping_cursor_valid() {
        let mut h = TabHistory::new(1, Route::Home);
        for i in 2..=(MAX_HISTORY_ENTRIES as u64 + 15) {
            assert!(h.push(i, Route::Artist(format!("a-{i}"))));
        }
        assert_eq!(h.entries.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(h.cursor, MAX_HISTORY_ENTRIES - 1);
        assert_eq!(
            h.current(),
            &Route::Artist(format!("a-{}", MAX_HISTORY_ENTRIES + 15))
        );
    }

    #[test]
    fn split_tab_histories_stay_isolated() {
        let mut m = TabManager::default();
        let tab2 = m.alloc_id();
        m.insert_tab(tab2.clone(), Route::Release("r1".into()), None);
        // tab2 opened directly on Release -> cannot go back yet.
        assert!(!m.histories.get(&tab2).unwrap().can_go_back());

        // Push another route on tab-1 directly.
        let entry_id = m.alloc_entry_id();
        m.histories
            .get_mut("tab-1")
            .unwrap()
            .push(entry_id, Route::Artist("a1".into()));
        assert!(m.histories.get("tab-1").unwrap().can_go_back());
        assert!(!m.histories.get(&tab2).unwrap().can_go_back());

        assert!(m.histories.get_mut("tab-1").unwrap().go_back());
        assert_eq!(m.histories.get("tab-1").unwrap().current(), &Route::Home);
        assert_eq!(
            m.histories.get(&tab2).unwrap().current(),
            &Route::Release("r1".into())
        );
    }
}
