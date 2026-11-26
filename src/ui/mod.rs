//! App-owned styled controls.

pub mod accounts;
pub mod discography;
pub mod motion;
pub mod player_dock;
pub mod search_bar;
pub mod select;
pub mod sidebar;
pub mod tabs;

pub use select::{filter_searchable_select, filter_select, search_target};

use nsh_base::{ButtonElement, ContextMenuElement, LinkElement, button, context_menu, link, menu_item, tab, tabs, theme};
use nsh_core::{element::ScrollEvent, prelude::*};

/// Lookahead margin (in points) beyond the visible scroll viewport before
/// triggering lazy cover art loads.
pub const COVER_PREFETCH_MARGIN: f32 = 160.0;

/// Tracks the visible vertical range of an ancestor `scroll()` container so
/// descendants can defer mounting remote cover images until they approach the viewport.
#[derive(Clone, Copy)]
pub struct ScrollViewport {
    scroll_y: Signal<f32>,
    viewport_h: Signal<f32>,
    offset_y: Memo<Option<f32>>,
}

impl ScrollViewport {
    pub fn new() -> Self {
        Self {
            scroll_y: signal(0.0_f32),
            viewport_h: signal(0.0_f32),
            offset_y: computed(|| Some(0.0_f32)),
        }
    }

    pub fn set_viewport_height(&self, height: f32) {
        if height > 0.0 {
            self.viewport_h.set(height);
        }
    }

    pub fn set_scroll_y(&self, y: f32) {
        self.scroll_y.set(y.max(0.0));
    }

    /// Returns a child viewport shifted by a container's `origin.y` inside its parent.
    pub fn child_at(&self, child_origin_y: Signal<Option<f32>>) -> Self {
        let parent_offset = self.offset_y;
        Self {
            scroll_y: self.scroll_y,
            viewport_h: self.viewport_h,
            offset_y: computed(move || Some(parent_offset.get()? + child_origin_y.get()?)),
        }
    }

    /// Returns whether a child spanning `(origin_y, height)` inside this container
    /// intersects the visible scroll viewport (expanded by `margin`).
    pub fn is_visible(&self, bounds: Option<(f32, f32)>, margin: f32) -> bool {
        let vh = self.viewport_h.get();
        if vh <= 0.0 {
            return false;
        }
        let (Some(base_y), Some((origin_y, height))) = (self.offset_y.get(), bounds) else {
            return false;
        };
        let abs_top = base_y + origin_y;
        let abs_bottom = abs_top + height;
        let sy = self.scroll_y.get();
        abs_bottom >= sy - margin && abs_top <= sy + vh + margin
    }
}

pub fn heading(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .text_2xl()
        .font_weight(FontWeight::SEMIBOLD)
}

pub fn body(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .text_sm()
        .text_color(move || theme().muted_foreground)
}

pub fn error_text(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .text_sm()
        .text_color(move || theme().destructive)
}

pub fn pluralize(count: usize, singular: &str, plural: &str) -> SharedString {
    if count == 1 {
        SharedString::from(format!("1 {singular}"))
    } else {
        SharedString::from(format!("{count} {plural}"))
    }
}

/// Centered scrollable page container with consistent horizontal padding and safe-area bottom inset.
pub fn page_scroll(max_width: f32, content: impl IntoElement) -> impl IntoElement {
    page_scroll_with_viewport(max_width, move |_| content)
}

/// Like [`page_scroll`], exposing a [`ScrollViewport`] anchored at the top of the padded content area.
pub fn page_scroll_with_viewport<E: IntoElement>(
    max_width: f32,
    content: impl FnOnce(ScrollViewport) -> E,
) -> impl IntoElement {
    let vp = ScrollViewport::new();
    let content_top = signal(None::<f32>);
    let content_vp = vp.child_at(content_top);
    scroll()
        .flex_1()
        .label("Page content")
        .on_layout(move |bounds: &Bounds<Points>| {
            vp.set_viewport_height(bounds.size.height.0);
        })
        .on_scroll(move |event: &ScrollEvent| {
            vp.set_scroll_y(event.offset.y.0);
            vp.set_viewport_height(event.size.height.0);
        })
        .child(
            view().flex_row().justify_center().child(
                view()
                    .max_w(px(max_width))
                    .w_full()
                    .px_8()
                    .py_10()
                    .pb_safe_area_plus(px(24.0))
                    .child(
                        view()
                            .w_full()
                            .on_layout(move |bounds: &Bounds<Points>| {
                                content_top.set(Some(bounds.origin.y.0));
                            })
                            .child(content(content_vp)),
                    ),
            ),
        )
}

/// Inline disclosure toggle with chevron, label, and accessible expand/collapse name.
pub fn disclosure_button(
    open: Signal<bool>,
    label: impl IntoReactive<SharedString>,
    show_a11y: &'static str,
    hide_a11y: &'static str,
) -> ButtonElement {
    button()
        .on_press(move || open.update(|v| *v = !*v))
        .accessibility_label(move || {
            Some(SharedString::from(if open.get() {
                hide_a11y
            } else {
                show_a11y
            }))
        })
        .flex_row()
        .items_center()
        .gap_2()
        .py_1()
        .rounded_md()
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(0.8))
        .transition_colors()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(text(move || if open.get() { "▾" } else { "▸" }))
        .child(
            text(label)
                .tabular_nums()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
}

pub fn focus_ring(
    style: nsh_core::element::StyleRefinement,
) -> nsh_core::element::StyleRefinement {
    style.outline(px(2.0)).outline_color(move || theme().ring)
}

pub fn styled_context_menu(trigger: impl IntoElement) -> ContextMenuElement {
    context_menu()
        .popup_style(|style| {
            style
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_md()
        })
        .trigger(trigger)
}

pub fn menu_action(label: &'static str, on_select: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .on_select(on_select)
        .px_3()
        .py_1p5()
        .rounded_md()
        .hover(|style| style.bg(move || theme().accent))
        .child(text(label).text_xs())
}

pub fn action(label: &'static str, on_press: impl Fn() + 'static) -> impl IntoElement {
    button()
        .on_press(on_press)
        .h_9()
        .px_4()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .bg(move || theme().primary)
        .active(|style| style.opacity(0.82).scale(0.98))
        .transition_colors()
        .transition_transform()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().primary_foreground),
        )
}

pub fn surface() -> View {
    view()
        .rounded_lg()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
}

/// Compact pill badge for status or metadata labels.
pub fn badge(label: impl IntoReactive<SharedString>) -> impl IntoElement {
    view()
        .px_2()
        .py_0p5()
        .rounded_full()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().secondary)
        .flex_shrink_0()
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}

pub fn cover(url: String, title: String, size: f32) -> impl IntoElement {
    lazy_cover(url, title, size, || true)
}

/// Renders a cover placeholder and defers mounting the remote `image(url)` until
/// `load()` first returns `true`. Once triggered, the image stays mounted so
/// scrolling back does not flicker or re-fetch.
pub fn lazy_cover(
    url: String,
    title: String,
    size: f32,
    load: impl Fn() -> bool + 'static,
) -> impl IntoElement {
    let loaded = signal(false);
    let should_load = signal(false);
    if !url.is_empty() {
        effect(move || {
            if should_load.get_untracked() {
                return;
            }
            if load() {
                should_load.set(true);
            }
        });
    }
    view()
        .size(px(size))
        .relative()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded_md()
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .child((!url.is_empty()).then(|| {
            when(move || should_load.get(), move || {
                image(url.clone())
                    .size(px(size))
                    .object_fit(ResizeMode::Cover)
                    .label(format!("Cover art for {title}"))
                    .fade_duration(motion::FAST_MS)
                    .on_load(
                        move |_: &nsh_core::element::Size<nsh_core::element::DevicePixels>| {
                            loaded.set(true)
                        },
                    )
                    .on_error(move |_: &str| loaded.set(false))
            })
        }))
        .child(when(move || !loaded.get(), || {
            view()
                .absolute()
                .inset_0()
                .items_center()
                .justify_center()
                .child(
                    text("?")
                        .text_2xl()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || theme().muted_foreground),
                )
        }))
}

/// Wires a styled `View` as a button that opens in the active tab on click, or
/// in a new tab on `Cmd+click` (macOS) / `Ctrl+click` (Windows, Linux),
/// middle-click, or right-click → *Open in New Tab*.
pub fn new_tab_trigger(
    trigger: View,
    label: impl Into<SharedString>,
    on_open: impl Fn(bool) + Clone + 'static,
) -> impl IntoElement {
    let middle_open = on_open.clone();
    let menu_open = on_open.clone();
    styled_context_menu(
        trigger
            .role(AccessibilityRole::Button)
            .focusable(true)
            .label(label.into())
            .on_press(move |event: &PressEvent| {
                let primary = if apple_keys() {
                    event.modifiers.cmd
                } else {
                    event.modifiers.ctrl
                };
                on_open(primary);
            })
            .on_mouse_up(move |event: &MouseEvent| {
                if event.button == Some(MouseButton::Middle) {
                    middle_open(true);
                }
            }),
    )
    .child(menu_action("Open in New Tab", move || menu_open(true)))
}

/// A navigable item that opens `route` in the active tab on click, or in a
/// new tab on `Cmd+click` (macOS) / `Ctrl+click` (Windows, Linux),
/// middle-click, or right-click → *Open in New Tab*.
pub fn route_link(
    route: crate::nav::Route,
    label: impl Into<SharedString>,
    content: impl IntoElement,
) -> impl IntoElement {
    new_tab_trigger(
        view().child(content),
        label,
        move |in_new_tab| crate::nav::open_route(route.clone(), in_new_tab),
    )
}

/// Segmented tab strip backed by `nsh_base::tabs` for roving focus and a native sliding indicator.
pub fn segmented_tabs<T: Copy + PartialEq + 'static>(
    accessibility_label: &'static str,
    current: Signal<T>,
    options: &'static [(T, &'static str)],
    on_select: impl Fn(T) + Clone + 'static,
) -> impl IntoElement {
    tabs()
        .accessibility_label(accessibility_label)
        .flex_row()
        .items_center()
        .self_start()
        .gap_1()
        .p_1()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().muted)
        .indicator_style(|style| {
            style
                .top_1()
                .bottom_1()
                .rounded_sm()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().card)
        })
        .children(options.iter().map(move |&(value, label)| {
            let on_select = on_select.clone();
            let is_selected = move || current.get() == value;
            // Leave each tab's resting background transparent so the sliding indicator remains visible behind it.
            tab()
                .selected(is_selected)
                .on_press(move || on_select(value))
                .group()
                .px_3()
                .py_1()
                .rounded_sm()
                .hover(|style| style.bg(move || theme().accent.opacity(0.5)))
                .active(|style| style.opacity(0.8))
                .transition()
                .duration(motion::FAST_MS)
                .focus_visible(focus_ring)
                .child(
                    text(label)
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if is_selected() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        })
                        .group_hover(|style| style.text_color(move || theme().foreground))
                        .transition_colors()
                        .duration(motion::FAST_MS),
                )
        }))
}

/// Bordered secondary action button with hover, press, focus-visible, and disabled states.
pub fn secondary_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .on_press(on_press)
        .h_9()
        .px_4()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().card)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| {
            if !reduce_motion() {
                style.opacity(0.82).scale(0.98)
            } else {
                style.opacity(0.82)
            }
        })
        .disabled_style(|style| style.opacity(0.5))
        .transition()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(label)
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}

/// Low-emphasis inline disclosure or toolbar button.
pub fn ghost_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .on_press(on_press)
        .px_2()
        .py_1()
        .rounded_md()
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().accent).opacity(0.8))
        .disabled_style(|style| style.opacity(0.5))
        .transition()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().muted_foreground),
        )
}

/// Underlined external resource link backed by `nsh_base::link`.
pub fn external_link<M>(
    label: impl IntoReactive<SharedString>,
    href: impl nsh_core::element::IntoProp<Option<SharedString>, M>,
) -> LinkElement {
    link()
        .href(href)
        .group()
        .rounded_sm()
        .hover(|style| style.opacity(0.85))
        .active(|style| style.opacity(0.65))
        .transition()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(label)
                .text_xs()
                .underline()
                .text_color(move || theme().muted_foreground)
                .group_hover(|style| style.text_color(move || theme().foreground))
                .transition_colors()
                .duration(motion::FAST_MS),
        )
}
