use std::collections::HashMap;

use nsh_core::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Charts,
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
pub struct TabEntry {
    pub id: SharedString,
    pub routes: Vec<Route>,
}

#[derive(Clone)]
pub struct TabManager {
    next_id: u64,
    pub tabs: Vec<TabEntry>,
    pub active_tab: SharedString,
    pub route_titles: HashMap<Route, SharedString>,
}

impl Default for TabManager {
    fn default() -> Self {
        let initial_id = SharedString::from("tab-1");
        let tabs = vec![TabEntry {
            id: initial_id.clone(),
            routes: Vec::new(),
        }];
        Self {
            next_id: 2,
            tabs,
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
}

pub fn manager() -> Signal<TabManager> {
    global::<TabManager>()
}

pub fn tab_ids() -> Vec<SharedString> {
    manager().with(|m| m.tabs.iter().map(|tab| tab.id.clone()).collect())
}

pub fn active_tab_id() -> SharedString {
    manager().with(|m| m.active_tab.clone())
}

pub fn active_tab_index() -> Option<usize> {
    manager().with(|m| m.tabs.iter().position(|tab| tab.id == m.active_tab))
}

pub fn tab_count() -> usize {
    manager().with(|m| m.tabs.len())
}

pub fn select_tab(id: &str) {
    let target = manager().with_untracked(|m| {
        (m.active_tab.as_ref() != id && m.tabs.iter().any(|tab| tab.id.as_ref() == id))
            .then(|| SharedString::from(id.to_owned()))
    });
    if let Some(target) = target {
        manager().update(|m| {
            m.active_tab = target;
        });
    }
}

/// Moves tab `from_id` so it sits at `to_index` (in the pre-removal indexing,
/// matching drop slots `0..=tabs.len()`).
pub fn move_tab(from_id: &str, to_index: usize) {
    manager().update(|m| {
        let Some(from_pos) = m.tabs.iter().position(|tab| tab.id.as_ref() == from_id) else {
            return;
        };
        let target = if to_index > from_pos {
            to_index.saturating_sub(1)
        } else {
            to_index
        }
        .min(m.tabs.len().saturating_sub(1));
        if from_pos == target {
            return;
        }
        let entry = m.tabs.remove(from_pos);
        m.tabs.insert(target, entry);
    });
}

pub fn active_is_home() -> bool {
    manager().with(|m| {
        m.tabs
            .iter()
            .find(|tab| tab.id == m.active_tab)
            .is_none_or(|tab| tab.routes.is_empty())
    })
}

pub fn active_root_is(route: &Route) -> bool {
    manager().with(|m| {
        m.tabs
            .iter()
            .find(|tab| tab.id == m.active_tab)
            .and_then(|tab| tab.routes.first())
            == Some(route)
    })
}

pub fn tab_stack(tab_id: &str) -> Vec<Route> {
    manager().with(|m| {
        m.tabs
            .iter()
            .find(|tab| tab.id.as_ref() == tab_id)
            .map(|tab| tab.routes.clone())
            .unwrap_or_default()
    })
}

pub fn tab_title(tab_id: &str) -> SharedString {
    manager().with(|m| {
        let top = m
            .tabs
            .iter()
            .find(|tab| tab.id.as_ref() == tab_id)
            .and_then(|tab| tab.routes.last());
        match top {
            None => SharedString::from("Home"),
            Some(Route::Charts) => SharedString::from("Charts"),
            Some(Route::Search(query, _, _)) => {
                let query = query.trim();
                if query.is_empty() {
                    SharedString::from("Search")
                } else {
                    SharedString::from(format!("Search: {query}"))
                }
            }
            Some(route @ Route::Artist(_)) => m
                .route_titles
                .get(route)
                .cloned()
                .unwrap_or_else(|| SharedString::from("Artist")),
            Some(route @ (Route::Release(_) | Route::ReleaseGroup(_))) => m
                .route_titles
                .get(route)
                .cloned()
                .unwrap_or_else(|| SharedString::from("Release")),
        }
    })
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
    let already_top = manager().with_untracked(|m| {
        m.tabs
            .iter()
            .find(|tab| tab.id == m.active_tab)
            .is_none_or(|tab| tab.routes.last() == Some(&route))
    });
    if already_top {
        return;
    }
    manager().update(|m| {
        if let Some(tab) = m.tabs.iter_mut().find(|tab| tab.id == m.active_tab) {
            tab.routes.push(route);
        }
    });
}

pub fn open_in_new_tab(route: Route) {
    manager().update(|m| {
        let id = m.alloc_id();
        m.tabs.push(TabEntry {
            id: id.clone(),
            routes: vec![route],
        });
        m.active_tab = id;
    });
}

pub fn open_route(route: Route, in_new_tab: bool) {
    if in_new_tab {
        open_in_new_tab(route);
    } else {
        open(route);
    }
}

pub fn new_tab() {
    manager().update(|m| {
        let id = m.alloc_id();
        m.tabs.push(TabEntry {
            id: id.clone(),
            routes: Vec::new(),
        });
        m.active_tab = id;
    });
}

pub fn close_tab(id: &str) {
    manager().update(|m| {
        if m.tabs.len() <= 1 {
            if let Some(only) = m.tabs.first_mut() {
                only.routes.clear();
                m.active_tab = only.id.clone();
            }
            return;
        }
        let Some(pos) = m.tabs.iter().position(|tab| tab.id.as_ref() == id) else {
            return;
        };
        let was_active = m.active_tab.as_ref() == id;
        m.tabs.remove(pos);
        if was_active {
            let next_pos = pos.min(m.tabs.len() - 1);
            m.active_tab = m.tabs[next_pos].id.clone();
        }
    });
}

pub fn close_active_tab() {
    let active = manager().with_untracked(|m| m.active_tab.clone());
    close_tab(&active);
}

pub fn select_tab_index(index: usize) {
    let next_id = manager().with_untracked(|m| {
        if m.tabs.is_empty() {
            return None;
        }
        let target = if index >= 8 {
            m.tabs.len() - 1
        } else {
            index.min(m.tabs.len() - 1)
        };
        let id = &m.tabs[target].id;
        (*id != m.active_tab).then(|| id.clone())
    });
    if let Some(next_id) = next_id {
        manager().update(|m| {
            m.active_tab = next_id;
        });
    }
}

pub fn step_tab(delta: isize) {
    let next_id = manager().with_untracked(|m| {
        if m.tabs.len() <= 1 {
            return None;
        }
        let current = m
            .tabs
            .iter()
            .position(|tab| tab.id == m.active_tab)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(m.tabs.len() as isize) as usize;
        let id = &m.tabs[next].id;
        (*id != m.active_tab).then(|| id.clone())
    });
    if let Some(next_id) = next_id {
        manager().update(|m| {
            m.active_tab = next_id;
        });
    }
}

pub fn truncate_tab(tab_id: &str, depth: usize) {
    let needs_truncate = manager().with_untracked(|m| {
        m.tabs
            .iter()
            .find(|tab| tab.id.as_ref() == tab_id)
            .is_some_and(|tab| tab.routes.len() > depth)
    });
    if needs_truncate {
        manager().update(|m| {
            if let Some(tab) = m.tabs.iter_mut().find(|tab| tab.id.as_ref() == tab_id) {
                tab.routes.truncate(depth);
            }
        });
    }
}

pub fn home() {
    let has_routes = manager().with_untracked(|m| {
        m.tabs
            .iter()
            .find(|tab| tab.id == m.active_tab)
            .is_some_and(|tab| !tab.routes.is_empty())
    });
    if has_routes {
        manager().update(|m| {
            if let Some(tab) = m.tabs.iter_mut().find(|tab| tab.id == m.active_tab) {
                tab.routes.clear();
            }
        });
    }
}

pub fn home_in_new_tab() {
    new_tab();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs_with_ids(ids: &[&str]) -> TabManager {
        TabManager {
            next_id: ids.len() as u64 + 1,
            tabs: ids
                .iter()
                .map(|id| TabEntry {
                    id: SharedString::from((*id).to_owned()),
                    routes: Vec::new(),
                })
                .collect(),
            active_tab: SharedString::from(ids[0].to_owned()),
            route_titles: HashMap::new(),
        }
    }

    fn apply_move(m: &mut TabManager, from_id: &str, to_index: usize) {
        let Some(from_pos) = m.tabs.iter().position(|tab| tab.id.as_ref() == from_id) else {
            return;
        };
        let target = if to_index > from_pos {
            to_index.saturating_sub(1)
        } else {
            to_index
        }
        .min(m.tabs.len().saturating_sub(1));
        if from_pos != target {
            let entry = m.tabs.remove(from_pos);
            m.tabs.insert(target, entry);
        }
    }

    #[test]
    fn move_tab_reorders_forward_and_backward() {
        let mut m = tabs_with_ids(&["t1", "t2", "t3", "t4"]);
        apply_move(&mut m, "t1", 3);
        let ids: Vec<&str> = m.tabs.iter().map(|t| t.id.as_ref()).collect();
        assert_eq!(ids, vec!["t2", "t3", "t1", "t4"]);

        apply_move(&mut m, "t4", 0);
        let ids: Vec<&str> = m.tabs.iter().map(|t| t.id.as_ref()).collect();
        assert_eq!(ids, vec!["t4", "t2", "t3", "t1"]);
    }
}
