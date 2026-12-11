//! App-owned styled controls.

pub mod accounts;
pub mod discography;
pub mod markdown_editor;
pub mod motion;
pub mod player_dock;
pub mod playlist_dialog;
pub mod playlist_menu;
pub mod rating;
pub mod search_bar;
pub mod select;
pub mod sidebar;
pub mod tabs;
pub mod toast;

pub use select::{filter_searchable_select, filter_select, search_target};

use nsh_base::{ButtonElement, Input, LinkElement, PopoverElement, button, input, link, popover, tab, tabs, theme};
use nsh_core::{
    element::desktop::{MenuItem, popup_menu_at},
    prelude::*,
};

pub const BODY_TEXT_SIZE: f32 = 14.0;
pub const BODY_LINE_HEIGHT: f32 = 20.0;

pub fn heading(value: impl IntoReactive<SharedString>) -> impl IntoElement {
    text(value)
        .text_2xl()
        .font_weight(FontWeight::SEMIBOLD)
}

pub fn body(value: impl IntoReactive<SharedString>) -> Text {
    text(value)
        .text_sm()
        .text_color(move || theme().muted_foreground)
}

pub fn body_text(value: impl IntoReactive<SharedString>) -> Text {
    text(value)
        .text_size(px(BODY_TEXT_SIZE))
        .line_height(px(BODY_LINE_HEIGHT))
        .text_color(move || theme().foreground)
}

pub fn error_text(value: impl IntoReactive<SharedString>) -> Text {
    text(value)
        .select_text()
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
    scroll().flex_1().label("Page content").child(
        view().flex_row().justify_center().child(
            view()
                .max_w(px(max_width))
                .w_full()
                .px_8()
                .py_10()
                .pb_safe_area_plus(px(24.0))
                .child(content),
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
        .expanded(move || Some(open.get()))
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
        .active(|style| style.opacity(motion::PRESS_OPACITY))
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

pub fn primary_button(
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
        .bg(move || theme().primary)
        .active(|style| style.opacity(motion::PRESS_SUBTLE_OPACITY).scale(0.98))
        .disabled_style(|style| style.opacity(0.5))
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
    let url = SharedString::from(url);
    let title = SharedString::from(title);
    reactive_cover(move || url.clone(), move || title.clone(), size)
}

/// Cover art cell for virtualized lists where `url` and `title` change as rows recycle.
pub fn reactive_cover(
    url: impl Fn() -> SharedString + Clone + 'static,
    title: impl Fn() -> SharedString + Clone + 'static,
    size: f32,
) -> impl IntoElement {
    let loaded_url = signal(None::<SharedString>);
    let url_for_src = url.clone();
    let url_for_load = url.clone();
    let url_for_placeholder = url;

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
        .child(
            image(move || nsh_core::element::ImageSrc::from(url_for_src()))
                .size(px(size))
                .object_fit(ResizeMode::Cover)
                .label(move || format!("Cover art for {}", title()))
                .fade_duration(motion::FAST_MS)
                .on_load(
                    move |_: &nsh_core::element::Size<nsh_core::element::DevicePixels>| {
                        let current = url_for_load();
                        loaded_url.set((!current.is_empty()).then_some(current));
                    },
                )
                .on_error(move |_: &str| loaded_url.set(None)),
        )
        .child(when(
            move || {
                let current = url_for_placeholder();
                current.is_empty() || loaded_url.with(|loaded| loaded.as_ref() != Some(&current))
            },
            || {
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
            },
        ))
}

/// Shared footer for infinite-scroll lists: quiet loading status and recoverable retry on error.
pub fn infinite_load_footer(
    loading_more: Signal<bool>,
    error: Signal<Option<String>>,
    loading_label: &'static str,
    retry_a11y: &'static str,
    on_retry: impl Fn() + Clone + 'static,
) -> impl IntoElement {
    view()
        .w_full()
        .child(when(
            move || loading_more.get(),
            move || {
                view().flex_row().justify_center().py_3().child(
                    text(loading_label)
                        .text_xs()
                        .text_color(move || theme().muted_foreground),
                )
            },
        ))
        .child(when(
            move || error.with(Option::is_some),
            move || {
                let on_retry = on_retry.clone();
                view()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_2()
                    .child(error_text(move || error.get().unwrap_or_default()))
                    .child(ghost_button("Retry", on_retry).accessibility_label(retry_a11y))
            },
        ))
}

/// Compact horizontal error row with recoverable `Retry` action for partial page sections.
pub fn inline_error(
    message: impl IntoReactive<SharedString>,
    retry_a11y: &'static str,
    on_retry: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(error_text(message))
        .child(ghost_button("Retry", on_retry).accessibility_label(retry_a11y))
}

/// Full-page error card with `Retry` and an optional `← Go back` action when the tab has history.
pub fn page_error(
    tab_id: SharedString,
    message: impl IntoReactive<SharedString>,
    retry_a11y: &'static str,
    on_retry: impl Fn() + 'static,
) -> impl IntoElement {
    let can_back_tab = tab_id.clone();
    let go_back_tab = tab_id;
    surface()
        .p_5()
        .gap_3()
        .child(error_text(message))
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    outline_button("Retry", on_retry)
                        .h_8()
                        .px_3()
                        .accessibility_label(retry_a11y),
                )
                .child(when(
                    move || crate::nav::can_go_back_in(&can_back_tab),
                    move || {
                        let tab = go_back_tab.clone();
                        ghost_button("← Go back", move || crate::nav::go_back_in(&tab))
                            .h_8()
                            .px_3()
                            .accessibility_label("Go back to previous page")
                    },
                )),
        )
}

fn wire_new_tab_trigger(
    trigger: View,
    label: impl IntoReactive<SharedString>,
    on_open: impl Fn(bool) + Clone + 'static,
) -> View {
    let middle_open = on_open.clone();
    trigger
        .role(AccessibilityRole::Button)
        .focusable(true)
        .focus_visible(focus_ring)
        .label(label)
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
        })
}

/// Wires a styled `View` as a button that opens in the active tab on click, or
/// in a new tab on `Cmd+click` (macOS) / `Ctrl+click` (Windows, Linux) or middle-click,
/// leaving right-click context menu handling to an enclosing row container.
pub fn new_tab_trigger_without_context_menu(
    trigger: View,
    label: impl IntoReactive<SharedString>,
    on_open: impl Fn(bool) + Clone + 'static,
) -> impl IntoElement {
    wire_new_tab_trigger(trigger, label, on_open)
}

/// Wires a styled `View` as a button that opens in the active tab on click, or
/// in a new tab on `Cmd+click` (macOS) / `Ctrl+click` (Windows, Linux),
/// middle-click, or right-click → *Open in New Tab*.
pub fn new_tab_trigger(
    trigger: View,
    label: impl IntoReactive<SharedString>,
    on_open: impl Fn(bool) + Clone + 'static,
) -> impl IntoElement {
    let menu_open = on_open.clone();
    let menu_items = vec![MenuItem::new("Open in New Tab").on_select(move || menu_open(true))];
    wire_new_tab_trigger(trigger, label, on_open).on_context_menu(move |event: &ContextMenuEvent| {
        let items = menu_items.clone();
        let pos = event.page_position;
        spawn(async move {
            let _ = popup_menu_at(items, pos).await;
        });
    })
}

/// A navigable item that opens `route` in the active tab on click, or in a
/// new tab on `Cmd+click` (macOS) / `Ctrl+click` (Windows, Linux),
/// middle-click, or right-click → *Open in New Tab*.
pub fn route_link(
    route: crate::nav::Route,
    label: impl IntoReactive<SharedString>,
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
                .active(|style| style.opacity(motion::PRESS_OPACITY))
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

/// Compact square toolbar icon button matching top-bar control height.
pub fn toolbar_icon_button(
    glyph: &'static str,
    a11y_label: &'static str,
    disabled: impl Fn() -> bool + 'static,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .disabled(disabled)
        .on_press(on_press)
        .accessibility_label(a11y_label)
        .h_9()
        .w_9()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(motion::PRESS_SUBTLE_OPACITY))
        .disabled_style(|style| style.opacity(motion::DISABLED_ICON_OPACITY))
        .transition()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(glyph)
                .text_sm()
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
        .items_center()
        .justify_center()
        .px_2()
        .py_1()
        .rounded_md()
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.bg(move || theme().accent).opacity(motion::PRESS_OPACITY))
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

/// Bordered secondary action button with hover wash and focus ring.
pub fn outline_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .on_press(on_press)
        .items_center()
        .justify_center()
        .rounded(move || theme().radius)
        .border_1()
        .border_color(move || theme().border)
        .bg(move || theme().background)
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(motion::PRESS_SUBTLE_OPACITY))
        .disabled_style(|style| style.opacity(0.5))
        .transition()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().foreground),
        )
}

/// Low-emphasis destructive action button with hover wash and focus ring.
pub fn destructive_button(
    label: impl IntoReactive<SharedString>,
    on_press: impl Fn() + 'static,
) -> ButtonElement {
    button()
        .on_press(on_press)
        .px_2()
        .py_1()
        .rounded_md()
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(motion::PRESS_OPACITY))
        .disabled_style(|style| style.opacity(0.5))
        .transition_colors()
        .duration(motion::FAST_MS)
        .focus_visible(focus_ring)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(move || theme().destructive),
        )
}

/// Anchored popover with shared surface styling and reduced-motion-aware entrance/exit.
pub fn styled_popover() -> PopoverElement {
    popover()
        .offset(px(6.0))
        .popup_style(|style| {
            let styled = style
                .rounded_lg()
                .border_1()
                .border_color(move || theme().border)
                .bg(move || theme().popover)
                .shadow_md();
            if reduce_motion() {
                styled
            } else {
                styled.transition().duration(motion::FAST_MS)
            }
        })
        .popup_starting_style(|style| {
            if reduce_motion() {
                style
            } else {
                style.opacity(0.0).scale(0.97).translate_y(px(-4.0))
            }
        })
        .popup_ending_style(|style| {
            if reduce_motion() {
                style
            } else {
                style.opacity(0.0).scale(0.97).translate_y(px(-4.0))
            }
        })
}

/// Controlled text input styled with theme foreground, placeholder, caret, and focus ring tokens.
pub fn text_input(value: Signal<String>, placeholder: &'static str) -> Input {
    input()
        .value(move || value.get())
        .on_change(move |text: &str| value.set(text.to_owned()))
        .placeholder(placeholder)
        .placeholder_color(|| color(theme().muted_foreground))
        .caret_color(|| color(theme().primary))
        .text_color(move || theme().foreground)
        .focus(|style| style.border_color(move || theme().ring))
}

/// Shows a native destructive confirmation dialog. Returns `true` when confirmed.
pub async fn confirm_dialog(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cancel_label: impl Into<SharedString>,
    confirm_label: impl Into<SharedString>,
) -> bool {
    matches!(
        nsh_base::alert_dialog()
            .title(title)
            .description(description)
            .cancel("cancel", cancel_label)
            .destructive("confirm", confirm_label)
            .show()
            .await,
        Ok(res) if res.action.as_deref() == Some("confirm")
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
        .active(|style| style.opacity(motion::REFRESH_DIM_OPACITY))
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
