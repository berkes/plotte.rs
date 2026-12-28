use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use gui::app::PlotterApp;

#[test]
fn session_panel_leaves_log_configuration_to_toml() {
    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        PlotterApp::new(),
    );
    harness.run_steps(5);

    harness.get_by_label_contains("Session & log").click();
    harness.run_steps(2);

    assert!(harness.query_by_label("Save settings...").is_some());
    assert!(harness.query_by_label("Load settings...").is_some());
    assert!(harness.query_by_label("Save log...").is_none());
    assert!(harness.query_by_label("Logging enabled").is_none());
    assert!(harness.query_by_label("Log directory").is_none());
}
