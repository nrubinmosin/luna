//! A text's YAML header as a table in the library's preview.

use gpui::{App, IntoElement, ParentElement, SharedString, Styled, Window, div, px, rems};
use gpui_component::ActiveTheme;
use gpui_component::text::{
    FrontmatterPlugin, MarkdownNode, MarkdownParseContext, MarkdownPlugin,
    markdown_ast::{Node, Yaml},
};

const NAME: &str = "front-matter";

/// Reads the header as gpui-component's own plugin does, and draws it as that
/// plugin does but for one thing: in gpui-component 1.1.0 the cell of a name
/// ends short of its row where the value beside it takes several lines.
pub(super) struct FrontMatter;

struct Rows(Vec<(SharedString, SharedString)>);

impl MarkdownPlugin for FrontMatter {
    fn is_block(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        NAME
    }

    fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let Node::Yaml(yaml) = node else { return None };
        let plugin = FrontmatterPlugin::new();
        let read = plugin.parse(node, cx)?;
        // It keeps what it read to itself but for one text, in which a line of
        // a value looks like a name's: so each entry is given to it alone.
        let row = |entry: String| {
            let entry = plugin.parse(&Node::Yaml(Yaml { value: entry, position: yaml.position.clone() }), cx)?;
            let (name, value) = entry.as_text().split_once(": ")?;
            Some((name.to_owned().into(), value.to_owned().into()))
        };
        let rows = Rows(entries(&yaml.value).into_iter().map(row).collect::<Option<_>>()?);
        Some(MarkdownNode::new(NAME, rows).text(read.as_text().to_owned()).markdown(read.as_markdown().to_owned()))
    }

    fn render(&self, node: &MarkdownNode, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let rows = node.data::<Rows>().map_or(&[][..], |rows| &rows.0);
        div().flex().flex_col().overflow_hidden().rounded(theme.radius).border_1().border_color(theme.border).children(
            rows.iter().enumerate().map(|(i, (name, value))| {
                let row = if i + 1 < rows.len() { div().border_b_1().border_color(theme.border) } else { div() };
                row.flex()
                    .child(
                        div()
                            .flex_none()
                            .w(rems(12.))
                            .px(px(8.))
                            .py(px(4.))
                            .border_r_1()
                            .border_color(theme.border)
                            .bg(theme.description_list_label)
                            .text_color(theme.description_list_label_foreground)
                            .text_sm()
                            .child(name.clone()),
                    )
                    .child(div().flex_1().px(px(8.)).py(px(4.)).overflow_hidden().child(value.clone()))
            }),
        )
    }
}

/// The header's entries, each as a text of its own. Of what the plugin reads,
/// a line at the margin that is no comment starts one, and nothing else does:
/// a value's further lines are indented.
fn entries(yaml: &str) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    for line in yaml.lines().skip_while(|line| line.trim().is_empty() || line.starts_with('#')) {
        if line.trim().is_empty() || line.starts_with([' ', '\t', '#']) {
            if let Some(entry) = entries.last_mut() {
                entry.push('\n');
                entry.push_str(line);
            }
        } else {
            entries.push(line.to_owned());
        }
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::{FrontMatter, Rows};
    use gpui::{Context, IntoElement, Render, TestAppContext, Window};
    use gpui_component::text::{MarkdownExtensions, MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView, markdown_ast::Node};
    use std::sync::{Arc, Mutex};

    /// `FrontMatter`, and the rows it read.
    #[derive(Clone, Default)]
    struct Watched(Arc<Mutex<Vec<(String, String)>>>);

    impl MarkdownPlugin for Watched {
        fn is_block(&self) -> bool {
            FrontMatter.is_block()
        }

        fn name(&self) -> &str {
            FrontMatter.name()
        }

        fn parse(&self, node: &Node, cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
            let read = FrontMatter.parse(node, cx)?;
            let rows = &read.data::<Rows>()?.0;
            *self.0.lock().unwrap() = rows.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect();
            Some(read)
        }

        fn render(&self, node: &MarkdownNode, window: &mut Window, cx: &mut gpui::App) -> impl IntoElement {
            FrontMatter.render(node, window, cx)
        }
    }

    struct Preview(String, Watched);

    impl Render for Preview {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            TextView::markdown("preview", self.0.clone())
                .markdown_extensions(MarkdownExtensions::default().frontmatter())
                .plugin(self.1.clone())
        }
    }

    fn read(yaml: &str, cx: &mut TestAppContext) -> Vec<(String, String)> {
        cx.update(gpui_component::init);
        let watched = Watched::default();
        let preview = Preview(format!("---\n{yaml}\n---\n\nText.\n"), watched.clone());
        cx.add_window(|_, _| preview);
        cx.run_until_parked();
        let rows = watched.0.lock().unwrap();
        rows.clone()
    }

    fn pairs(rows: &[(&str, &str)]) -> Vec<(String, String)> {
        rows.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    #[gpui::test]
    fn a_line_of_a_value_is_no_key(cx: &mut TestAppContext) {
        let yaml = "description: |-\n  First line\n  name: example\nname: actual";
        assert_eq!(read(yaml, cx), pairs(&[("description", "First line\nname: example"), ("name", "actual")]));
    }

    #[gpui::test]
    fn a_value_keeps_its_own_lines(cx: &mut TestAppContext) {
        let yaml = "# who\n\nname: release\ndescription: |-\n  First line\n\n  # no comment\n# a comment\n  last: line\nempty:\n\nfolded: >-\n  one\n  two\nlast: end";
        let want = [
            ("name", "release"),
            ("description", "First line\n\n# no comment\nlast: line"),
            ("empty", ""),
            ("folded", "one two"),
            ("last", "end"),
        ];
        assert_eq!(read(yaml, cx), pairs(&want));
    }
}
