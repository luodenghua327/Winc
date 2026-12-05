//! 分栏预览的位置、鼠标交互与设置写回。

use super::*;
use crate::app::input::context_menu::MenuCommand;
use crate::layout::SettingControl;

#[test]
fn markdown_settings_save_split_preview_position_and_relayout_immediately() {
    let (mut app, dir) = readme("md-split-position-setting", false, PreviewMode::Split);
    let config_path = dir.join("settings.json");
    app.store.config_path = Some(config_path.clone());
    app.open_settings();
    app.settings_show_page(SettingsPage::Markdown);
    paint(&mut app);

    let setting = Setting::SplitPreviewPosition;
    assert_eq!(setting.control(), SettingControl::Choice);
    let right = MenuCommand::SplitPreviewPosition(false);
    let left = MenuCommand::SplitPreviewPosition(true);
    for (before, selected, preview_left) in [(right, left, true), (left, right, false)] {
        app.settings_open_menu(setting);
        assert_eq!(menu_commands(&app), [(right, true), (left, true)]);
        assert!(app.menu_checked(before));
        assert!(!app.menu_checked(selected));
        app.run_menu_command(selected);
        assert!(app.menu_checked(selected));
        assert_eq!(app.config.split_preview_left, Some(preview_left));
        let (saved, problems) = Config::load_from(&config_path);
        assert!(problems.is_empty());
        assert_eq!(saved.split_preview_left, Some(preview_left));
        assert_eq!(app.layout.split.x < app.layout.editor.x, preview_left);
    }
    app.settings.search.set_text(setting.label());
    app.settings_search_changed();
    assert!(app.settings_layout().row(setting).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}
