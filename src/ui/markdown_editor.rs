//! Reusable dual-mode Markdown editor (WYSIWYG Rich + raw Markdown) and Markdown viewer.

use std::collections::BTreeMap;

use nsh_base::{
    EditorClasses, PopoverEvent, TextViewClasses, TextViewLinkPressEvent, TextViewLinks, button,
    editor,
    rich_editor::{
        commands::{BoxCommand, tiptap},
        extensions::{
            markdown::{MarkdownOptions as RichMarkdownOptions, markdown as markdown_extension},
            starter::{marks, nodes, plugins as starter_plugins},
        },
        formats::{DocFormat, MarkdownFormat},
        model::{Attrs, Node, Schema, SchemaSpec},
        state::{EditorState, EditorStateConfig, Plugin, TextSelection},
        view::{EditorSession, NodeViews, RichEditorClasses, rich_editor},
    },
    text_view::{MarkdownOptions as TextViewMarkdownOptions, text_view},
    theme, toggle, toolbar, toolbar_separator,
};
use nsh_core::prelude::*;
use serde_json::Value;

use crate::ui;

/// Active editing surface for [`markdown_editor`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditorMode {
    #[default]
    Rich,
    Markdown,
}

const EDITOR_MODES: &[(EditorMode, &str)] = &[
    (EditorMode::Rich, "Rich"),
    (EditorMode::Markdown, "Markdown"),
];

/// CommonMark + GFM subset schema matching CritiqueBrainz Markdown support.
pub fn markdown_schema() -> Schema {
    let mut spec = SchemaSpec::default();
    spec.nodes = vec![
        nodes::doc(),
        nodes::paragraph(),
        nodes::heading(),
        nodes::blockquote(),
        nodes::code_block(),
        nodes::horizontal_rule(),
        nodes::ordered_list(),
        nodes::bullet_list(),
        nodes::list_item(),
        nodes::hard_break(),
        nodes::text(),
    ];
    spec.marks = vec![
        marks::bold(),
        marks::italic(),
        marks::strike(),
        marks::code(),
        marks::link(),
    ];
    Schema::new(spec).expect("valid markdown schema")
}

fn markdown_plugins(schema: &Schema) -> Vec<Plugin> {
    let mut plugins = markdown_extension(RichMarkdownOptions::default());
    plugins.extend(starter_plugins(schema));
    plugins
}

fn state_from_markdown(schema: &Schema, raw: &str) -> EditorState {
    let plugins = markdown_plugins(schema);
    let parsed = if raw.trim().is_empty() {
        None
    } else {
        MarkdownFormat::default().parse(schema, raw).ok()
    };
    let mut cfg = EditorStateConfig::new(schema.clone()).plugins(plugins);
    if let Some(doc) = parsed {
        cfg = cfg.doc(doc);
    }
    EditorState::create(cfg).expect("valid markdown editor state")
}

fn serialize_markdown(doc: &Node) -> String {
    MarkdownFormat::default()
        .serialize(doc)
        .unwrap_or_default()
        .trim_end_matches('\n')
        .to_owned()
}

fn create_session(initial_md: &str) -> (Schema, EditorSession) {
    let schema = markdown_schema();
    let state = state_from_markdown(&schema, initial_md);
    let session = EditorSession::new(state, NodeViews::new());
    (schema, session)
}

fn attrs_with(key: &str, value: Value) -> Attrs {
    let mut attrs = Attrs::new();
    attrs.insert(key.into(), value);
    attrs
}

/// Dual-mode Markdown editor backed by a single `Signal<String>` source of truth.
pub fn markdown_editor(
    value: Signal<String>,
    mode: Signal<EditorMode>,
    placeholder: &'static str,
) -> impl IntoElement {
    let initial = value.get_untracked();
    let (schema, session) = create_session(&initial);
    let selection_rev = signal(0_u64);
    let link_open = signal(false);
    let link_url = signal(String::new());
    let link_input_ref = element_ref();

    let session_for_switch = session.clone();
    let schema_for_switch = schema.clone();
    let switch_mode = move |next: EditorMode| {
        if mode.get_untracked() == next {
            return;
        }
        match next {
            EditorMode::Markdown => {
                let md = serialize_markdown(session_for_switch.state().doc());
                value.set(md);
                link_open.set(false);
                mode.set(EditorMode::Markdown);
            }
            EditorMode::Rich => {
                let raw = value.get_untracked();
                let next_state = state_from_markdown(&schema_for_switch, &raw);
                session_for_switch.update_state(next_state);
                selection_rev.update(|r| *r = r.wrapping_add(1));
                mode.set(EditorMode::Rich);
            }
        }
    };

    let session_for_rich_change = session.clone();
    let session_for_toolbar = session.clone();
    let schema_for_toolbar = schema.clone();

    ui::surface()
        .overflow_hidden()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2()
                .py_1p5()
                .border_b_1()
                .border_color(move || theme().border)
                .bg(move || theme().muted.opacity(ui::motion::SUBTLE_TINT_OPACITY))
                .child(
                    when(move || mode.get() == EditorMode::Rich, {
                        let session = session_for_toolbar.clone();
                        let schema = schema_for_toolbar.clone();
                        move || {
                            formatting_toolbar(
                                schema.clone(),
                                session.clone(),
                                selection_rev,
                                link_open,
                                link_url,
                                link_input_ref,
                            )
                        }
                    })
                    .otherwise(|| {
                        text("Raw Markdown")
                            .px_1()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(move || theme().muted_foreground)
                    }),
                )
                .child(ui::segmented_tabs(
                    "Editor mode",
                    mode,
                    EDITOR_MODES,
                    switch_mode,
                )),
        )
        .child(
            when(move || mode.get() == EditorMode::Rich, {
                let session = session.clone();
                let session_change = session_for_rich_change.clone();
                move || {
                    let session_for_on_change = session_change.clone();
                    rich_editor()
                        .editor(session.clone())
                        .placeholder(placeholder)
                        .accessibility_label("Review editor")
                        .classes(rich_editor_classes())
                        .min_h(px(160.0))
                        .max_h(px(360.0))
                        .on_change(move |_: &_| {
                            let md = serialize_markdown(session_for_on_change.state().doc());
                            value.set(md);
                            selection_rev.update(|r| *r = r.wrapping_add(1));
                        })
                        .on_selection_change(move |_: &_| {
                            selection_rev.update(|r| *r = r.wrapping_add(1));
                        })
                }
            })
            .otherwise(move || {
                let mut classes = EditorClasses::default();
                classes.content = Some("p-3".into());
                editor()
                    .language("markdown")
                    .value(move || Some(SharedString::from(value.get())))
                    .on_change(move |next: &SharedString| value.set(next.to_string()))
                    .placeholder(placeholder)
                    .accessibility_label("Raw Markdown review editor")
                    .soft_wrap(true)
                    .line_numbers(false)
                    .folding(false)
                    .indent_guides(false)
                    .active_line(false)
                    .min_rows(8_u32)
                    .max_rows(20_u32)
                    .font_size(px(13.0))
                    .line_height(px(20.0))
                    .classes(classes)
            }),
        )
}

#[allow(clippy::too_many_arguments)]
fn formatting_toolbar(
    schema: Schema,
    session: EditorSession,
    selection_rev: Signal<u64>,
    link_open: Signal<bool>,
    link_url: Signal<String>,
    link_input_ref: ElementRef,
) -> impl IntoElement {
    let run_cmd = {
        let session = session.clone();
        move |cmd: BoxCommand| {
            session.run(&cmd);
            session.focus();
            selection_rev.update(|r| *r = r.wrapping_add(1));
        }
    };

    let mark_toggle = |label: &'static str, a11y: &'static str, mark_name: &'static str| {
        let mark_ty = schema.mark_type(mark_name).expect("mark in markdown schema");
        let session_active = session.clone();
        let run = run_cmd.clone();
        let is_active = move || {
            selection_rev.get();
            session_active.is_active(Some(mark_name), None)
        };
        toolbar_toggle(label, a11y, is_active, move || {
            run(tiptap::toggle_mark(mark_ty.clone(), Attrs::new(), true));
        })
    };

    let heading_ty = schema.node_type("heading").expect("heading");
    let paragraph_ty = schema.node_type("paragraph").expect("paragraph");
    let blockquote_ty = schema.node_type("blockquote").expect("blockquote");
    let bullet_ty = schema.node_type("bulletList").expect("bulletList");
    let ordered_ty = schema.node_type("orderedList").expect("orderedList");
    let list_item_ty = schema.node_type("listItem").expect("listItem");

    let h2_active = {
        let session = session.clone();
        move || {
            selection_rev.get();
            session.is_active(Some("heading"), Some(attrs_with("level", Value::from(2))))
        }
    };
    let quote_active = {
        let session = session.clone();
        move || {
            selection_rev.get();
            session.is_active(Some("blockquote"), None)
        }
    };
    let bullet_active = {
        let session = session.clone();
        move || {
            selection_rev.get();
            session.is_active(Some("bulletList"), None)
        }
    };
    let ordered_active = {
        let session = session.clone();
        move || {
            selection_rev.get();
            session.is_active(Some("orderedList"), None)
        }
    };

    let run_h2 = run_cmd.clone();
    let run_quote = run_cmd.clone();
    let run_bullet = run_cmd.clone();
    let run_ordered = run_cmd.clone();
    let list_item_bullet = list_item_ty.clone();
    let list_item_ordered = list_item_ty;

    toolbar()
        .accessibility_label("Formatting toolbar")
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(mark_toggle("B", "Bold", "bold"))
        .child(mark_toggle("I", "Italic", "italic"))
        .child(mark_toggle("S", "Strikethrough", "strike"))
        .child(mark_toggle("</>", "Inline code", "code"))
        .child(
            toolbar_separator()
                .w(px(1.0))
                .h(px(16.0))
                .mx_0p5()
                .bg(move || theme().border),
        )
        .child(toolbar_toggle("H2", "Heading", h2_active, move || {
            run_h2(tiptap::toggle_node(
                heading_ty.clone(),
                paragraph_ty.clone(),
                attrs_with("level", Value::from(2)),
            ));
        }))
        .child(toolbar_toggle("“", "Blockquote", quote_active, move || {
            run_quote(tiptap::toggle_wrap(blockquote_ty.clone(), Attrs::new()));
        }))
        .child(toolbar_toggle(
            "•",
            "Bulleted list",
            bullet_active,
            move || {
                run_bullet(tiptap::toggle_list(
                    bullet_ty.clone(),
                    list_item_bullet.clone(),
                    false,
                    Attrs::new(),
                ));
            },
        ))
        .child(toolbar_toggle(
            "1.",
            "Numbered list",
            ordered_active,
            move || {
                run_ordered(tiptap::toggle_list(
                    ordered_ty.clone(),
                    list_item_ordered.clone(),
                    false,
                    Attrs::new(),
                ));
            },
        ))
        .child(
            toolbar_separator()
                .w(px(1.0))
                .h(px(16.0))
                .mx_0p5()
                .bg(move || theme().border),
        )
        .child(link_popover(
            schema,
            session,
            selection_rev,
            link_open,
            link_url,
            link_input_ref,
        ))
}

fn toolbar_toggle(
    label: &'static str,
    accessibility_label: &'static str,
    pressed: impl Fn() -> bool + Clone + 'static,
    on_toggle: impl Fn() + 'static,
) -> impl IntoElement {
    let pressed_for_text = pressed.clone();
    toggle()
        .pressed(pressed)
        .on_change(move |_: &bool| on_toggle())
        .accessibility_label(accessibility_label)
        .h_7()
        .min_w(px(28.0))
        .px_1p5()
        .items_center()
        .justify_center()
        .rounded_sm()
        .hover(|style| style.bg(move || theme().accent))
        .active(|style| style.opacity(ui::motion::PRESS_OPACITY))
        .pressed_style(|style| style.bg(move || theme().accent))
        .transition_colors()
        .duration(ui::motion::FAST_MS)
        .focus_visible(ui::focus_ring)
        .child(
            text(label)
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if pressed_for_text() {
                        theme().foreground
                    } else {
                        theme().muted_foreground
                    }
                }),
        )
}

fn link_popover(
    schema: Schema,
    session: EditorSession,
    selection_rev: Signal<u64>,
    open: Signal<bool>,
    url: Signal<String>,
    input_ref: ElementRef,
) -> impl IntoElement {
    let link_ty = schema.mark_type("link").expect("link");
    let link_active = {
        let session = session.clone();
        move || {
            selection_rev.get();
            session.is_active(Some("link"), None)
        }
    };
    let link_active_bg = link_active.clone();
    let link_active_text = link_active.clone();

    let session_on_open = session.clone();
    let session_apply = session.clone();
    let session_remove_check = session.clone();
    let session_remove = session;
    let link_ty_apply = link_ty.clone();
    let link_ty_remove = link_ty;

    let apply_link = move || {
        let trimmed = url.with_untracked(|s| s.trim().to_owned());
        if trimmed.is_empty() {
            session_apply.run(&tiptap::unset_mark(link_ty_apply.clone(), true));
        } else {
            let state = session_apply.state();
            if state.selection().empty() && !session_apply.is_active(Some("link"), None) {
                if let Ok(mark) = link_ty_apply.create(Some(attrs_with("href", Value::from(trimmed.clone())))) {
                    let from = state.selection().from();
                    let text_node = state.schema().text(&trimmed, vec![mark]);
                    let mut tr = state.tr();
                    if tr.insert(from, text_node.into()).is_ok() {
                        let end = from + trimmed.encode_utf16().count();
                        tr.set_selection(TextSelection::create(tr.doc(), end, None));
                        let _ = session_apply.dispatch(tr);
                    }
                }
            } else {
                if state.selection().empty() {
                    session_apply.run(&tiptap::extend_mark_range(link_ty_apply.clone(), None));
                }
                session_apply.run(&tiptap::set_mark(
                    link_ty_apply.clone(),
                    attrs_with("href", Value::from(trimmed)),
                ));
            }
        }
        open.set(false);
        session_apply.focus();
        selection_rev.update(|r| *r = r.wrapping_add(1));
    };

    let apply_on_submit = apply_link.clone();

    ui::styled_popover()
        .open(move || Some(open.get()))
        .on_open_change(move |event: &PopoverEvent| {
            if let PopoverEvent::OpenChange(next, _) = *event {
                open.set(next);
            }
        })
        .on_open(move || {
            let existing = session_on_open
                .get_attributes("link")
                .get("href")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            url.set(existing);
            input_ref.focus();
        })
        .align(Align::Start)
        .trigger(
            button()
                .accessibility_label("Link")
                .selected(link_active)
                .h_7()
                .px_2()
                .items_center()
                .justify_center()
                .rounded_sm()
                .bg(move || {
                    if open.get() || link_active_bg() {
                        theme().accent
                    } else {
                        theme().background.opacity(0.0)
                    }
                })
                .hover(|style| style.bg(move || theme().accent))
                .active(|style| style.opacity(ui::motion::PRESS_OPACITY))
                .transition_colors()
                .duration(ui::motion::FAST_MS)
                .focus_visible(ui::focus_ring)
                .child(
                    text("Link")
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || {
                            if open.get() || link_active_text() {
                                theme().foreground
                            } else {
                                theme().muted_foreground
                            }
                        }),
                ),
        )
        .child(
            view()
                .w(px(280.0))
                .p_3()
                .gap_2()
                .child(
                    ui::text_input(url, "https://example.com")
                        .element_ref(&input_ref)
                        .h_8()
                        .px_2p5()
                        .text_xs()
                        .rounded_md()
                        .border_1()
                        .border_color(move || theme().input)
                        .bg(move || theme().background)
                        .on_submit(move |_: &str| apply_on_submit()),
                )
                .child(
                    view()
                        .flex_row()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(when(
                            move || {
                                selection_rev.get();
                                session_remove_check.is_active(Some("link"), None)
                            },
                            {
                                let session = session_remove.clone();
                                let link_ty = link_ty_remove.clone();
                                move || {
                                    let session = session.clone();
                                    let link_ty = link_ty.clone();
                                    ui::ghost_button("Remove", move || {
                                        session.run(&tiptap::unset_mark(link_ty.clone(), true));
                                        open.set(false);
                                        session.focus();
                                        selection_rev.update(|r| *r = r.wrapping_add(1));
                                    })
                                    .accessibility_label("Remove link")
                                }
                            },
                        ))
                        .child(
                            ui::outline_button("Apply", apply_link)
                                .h_7()
                                .px_2p5()
                                .accessibility_label("Apply link"),
                        ),
                ),
        )
}

fn rich_editor_classes() -> RichEditorClasses {
    let mut classes = RichEditorClasses::default();
    classes.content = Some("p-3 gap-2 min-h-[160px]".into());
    classes.placeholder = Some("text-sm text-muted-foreground".into());
    classes.list_marker = Some("text-sm text-muted-foreground".into());
    classes.nodes = Some(BTreeMap::from([
        ("paragraph".into(), "text-sm leading-5".into()),
        ("heading".into(), "font-semibold text-foreground mt-1".into()),
        ("heading[level=1]".into(), "text-lg".into()),
        ("heading[level=2]".into(), "text-base".into()),
        ("heading[level=3]".into(), "text-sm".into()),
        (
            "blockquote".into(),
            "border-l-2 border-border pl-3 text-muted-foreground".into(),
        ),
        ("bulletList".into(), "pl-5 gap-1".into()),
        ("orderedList".into(), "pl-5 gap-1".into()),
        (
            "codeBlock".into(),
            "rounded-md bg-muted px-3 py-2 font-mono text-xs".into(),
        ),
        ("horizontalRule".into(), "h-px bg-border my-2".into()),
    ]));
    classes.marks = Some(BTreeMap::from([
        ("bold".into(), "font-semibold".into()),
        ("italic".into(), "italic".into()),
        ("strike".into(), "line-through".into()),
        (
            "code".into(),
            "rounded bg-muted px-1 font-mono text-xs".into(),
        ),
        ("link".into(), "underline text-primary".into()),
    ]));
    classes
}

/// Renders Markdown review content using `nsh_base::text_view` with theme-token styling.
/// Only `http` and `https` links are opened externally.
pub fn markdown_view(markdown: impl Fn() -> SharedString + 'static) -> impl IntoElement {
    text_view()
        .markdown(move || Some(markdown()))
        .options(TextViewMarkdownOptions {
            math: false,
            ..Default::default()
        })
        .selectable(true)
        .links(TextViewLinks::Report)
        .on_link_press(|event: &TextViewLinkPressEvent| {
            let url = event.url.to_string();
            if crate::features::is_safe_http_url(&url) {
                spawn(async move {
                    let _ = open_url(&url).await;
                });
            }
        })
        .classes(review_text_view_classes())
        .gap_2()
        .text_size(px(ui::BODY_TEXT_SIZE))
        .line_height(px(ui::BODY_LINE_HEIGHT))
        .text_color(move || theme().foreground)
}

fn review_text_view_classes() -> TextViewClasses {
    TextViewClasses {
        heading: Some("font-semibold text-foreground mt-1".into()),
        heading1: Some("text-lg".into()),
        heading2: Some("text-base".into()),
        heading3: Some("text-sm".into()),
        blockquote: Some("border-l-2 border-border pl-3 text-muted-foreground".into()),
        code: Some("rounded bg-muted px-1 font-mono text-xs".into()),
        code_block: Some("rounded-md bg-muted px-3 py-2 font-mono text-xs".into()),
        link: Some("underline text-primary".into()),
        rule: Some("border-t border-border my-2".into()),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use nsh_base::rich_editor::extensions::code_block::highlights_code_blocks;

    use super::*;

    #[test]
    fn markdown_state_enables_code_block_highlighting() {
        let schema = markdown_schema();
        let state = state_from_markdown(&schema, "```rust\nlet x = 1;\n```");
        assert!(highlights_code_blocks(&state));
    }

    #[test]
    fn markdown_schema_excludes_non_markdown_marks() {
        let schema = markdown_schema();
        for mark in ["bold", "italic", "strike", "code", "link"] {
            assert!(schema.mark_type(mark).is_some(), "missing mark {mark}");
        }
        for excluded in ["underline", "highlight", "subscript", "superscript", "textStyle"] {
            assert!(
                schema.mark_type(excluded).is_none(),
                "unexpected non-markdown mark {excluded}"
            );
        }
        for node in [
            "doc",
            "paragraph",
            "heading",
            "blockquote",
            "codeBlock",
            "horizontalRule",
            "orderedList",
            "bulletList",
            "listItem",
            "hardBreak",
            "text",
        ] {
            assert!(schema.node_type(node).is_some(), "missing node {node}");
        }
    }

    #[test]
    fn markdown_round_trips_common_review_constructs() {
        let schema = markdown_schema();
        let sample = "## Great album\n\nFirst **bold**, *italic*, ~~old~~, `mix`, and [notes](https://example.com).\n\n> Standout opener.\n\n* Track one\n* Track two\n\n1. Part A\n2. Part B";
        let state = state_from_markdown(&schema, sample);
        let serialized = serialize_markdown(state.doc());

        let reparsed = state_from_markdown(&schema, &serialized);
        let reserialized = serialize_markdown(reparsed.doc());

        assert_eq!(serialized, reserialized);
        assert!(serialized.contains("## Great album"));
        assert!(serialized.contains("**bold**"));
        assert!(serialized.contains("*italic*"));
        assert!(serialized.contains("~~old~~"));
        assert!(serialized.contains("`mix`"));
        assert!(serialized.contains("[notes](https://example.com)"));
        assert!(serialized.contains("> Standout opener."));
    }
}
