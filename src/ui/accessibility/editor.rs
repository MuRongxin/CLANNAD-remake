use super::{Action, Node, Request, Role, Ui};
use crate::ui::legacy_import::Control;

pub(super) fn field(ui: &Ui, action: &Action) -> Option<(&'static str, String)> {
    Some(match action {
        Action::FontSearch => ("搜索字体", ui.font_browser.query.clone()),
        Action::ReviewSearch => ("搜索章节", ui.review_browser.query.clone()),
        Action::FontSizeInput => (
            "字号",
            ui.font_preferences.size(ui.font_edit_target).to_string(),
        ),
        Action::LegacyImport(Control::Focus) => {
            ("原存档位置", ui.legacy_import.reader_path().to_owned())
        }
        _ => return None,
    })
}

pub(super) fn configure(node: &mut Node, name: &str, value: &str) {
    node.set_role(Role::TextInput);
    node.set_label(name);
    node.set_value(value);
    node.add_action(Request::SetValue);
}

pub(super) fn replace(ui: &mut Ui, action: &Action, value: &str) {
    let text: String = value.chars().filter(|c| !c.is_control()).collect();
    match action {
        Action::FontSearch => {
            ui.focus_font_search();
            ui.font_browser.query.clear();
            ui.type_font_query(&text);
        }
        Action::ReviewSearch => {
            ui.focus_review_search();
            ui.review_browser.query.clear();
            ui.type_search_query(&text);
        }
        Action::FontSizeInput if text.parse::<u16>().is_ok() && text.len() <= 3 => {
            ui.begin_font_size_edit();
            ui.type_font_size(&text);
            ui.finish_font_size_edit();
        }
        Action::LegacyImport(Control::Focus) => ui.legacy_import.reader_set_path(text),
        _ => {}
    }
}
