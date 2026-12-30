use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use config::JobSettings;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{Key, Queryable};
use egui_kittest::Harness;
use gui::app::PlotterApp;
use gui::pen_library::{load, save, Pen};

static NEXT_DIR_ID: AtomicUsize = AtomicUsize::new(0);

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("plotte-rs-pens-{}-{id}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create test directory");
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn pen_library_roundtrips_name_and_color() {
    let dir = TestDir::new();
    let path = dir.path().join("nested").join("pens.toml");
    assert_eq!(load(&path).expect("missing library"), Vec::new());
    let pens = vec![
        Pen {
            name: "Fine black".into(),
            color: "#000000".into(),
        },
        Pen {
            name: "Red".into(),
            color: "#ff0000".into(),
        },
    ];

    save(&path, &pens).expect("save pen library");

    assert_eq!(load(&path).expect("load pen library"), pens);
    let text = std::fs::read_to_string(path).expect("read pens.toml");
    assert!(text.contains("[[pens]]"));
    assert!(text.contains("Fine black"));
    assert!(text.contains("#ff0000"));
    assert!(!text.contains("layer_pen"));
}

#[test]
fn app_loads_pens_and_saves_them_on_exit() {
    let dir = TestDir::new();
    let path = dir.path().join("pens.toml");
    let existing = vec![Pen {
        name: "Existing".into(),
        color: "#123456".into(),
    }];
    save(&path, &existing).expect("save initial pens");
    let app = PlotterApp::with_settings_and_pens_path(JobSettings::default(), Some(path.clone()));
    assert_eq!(app.pens(), existing.as_slice());

    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    harness
        .query_all_by_label_contains("Pens & layers")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Pens sidebar button")
        .click();
    harness.run_steps(2);
    harness
        .query_by_label_contains("Add pen")
        .expect("Add pen button")
        .click();
    harness.run_steps(2);
    assert_eq!(harness.state().pens().len(), 2);

    eframe::App::on_exit(harness.state_mut(), None);

    let saved = load(&path).expect("load saved pens");
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0], existing[0]);
    assert_eq!(saved[1].name, "Pen 2");
}

#[test]
fn app_persists_rename_and_remove_on_exit() {
    let dir = TestDir::new();
    let path = dir.path().join("pens.toml");
    let existing = vec![
        Pen {
            name: "First".into(),
            color: "#123456".into(),
        },
        Pen {
            name: "Second".into(),
            color: "#abcdef".into(),
        },
    ];
    save(&path, &existing).expect("save initial pens");
    let app = PlotterApp::with_settings_and_pens_path(JobSettings::default(), Some(path.clone()));
    let mut harness = Harness::new_state(
        |ctx, app: &mut PlotterApp| {
            gui::theme::install_theme(ctx);
            gui::theme::install_icons(ctx);
            gui::shell::ui(app, ctx);
        },
        app,
    );
    harness.run_steps(2);
    harness
        .query_all_by_label_contains("Pens & layers")
        .find(|node| node.raw_bounds().is_some_and(|bounds| bounds.x0 < 180.0))
        .expect("Pens sidebar button")
        .click();
    harness.run_steps(2);

    let name = harness
        .query_all_by_role(Role::TextInput)
        .next()
        .expect("first pen name");
    name.key_combination(&[Key::Home]);
    for _ in 0.."First".len() {
        name.key_combination(&[Key::Delete]);
    }
    name.type_text("Renamed");
    harness.run_steps(2);
    assert_eq!(harness.state().pens()[0].name, "Renamed");

    harness
        .query_all_by_role(Role::Label)
        .rfind(|node| node.value().as_deref() == Some(egui_phosphor::regular::X))
        .expect("remove second pen")
        .click();
    harness.run_steps(2);
    assert_eq!(harness.state().pens().len(), 1);

    eframe::App::on_exit(harness.state_mut(), None);

    let saved = load(&path).expect("load saved pens");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].name, "Renamed");
    assert_eq!(saved[0].color, "#123456");
}

#[test]
fn malformed_library_is_not_overwritten_on_exit() {
    let dir = TestDir::new();
    let path = dir.path().join("pens.toml");
    let original = "this is not valid TOML = [";
    std::fs::write(&path, original).expect("write malformed library");
    let mut app =
        PlotterApp::with_settings_and_pens_path(JobSettings::default(), Some(path.clone()));
    assert!(app.pens().is_empty());

    eframe::App::on_exit(&mut app, None);

    assert_eq!(
        std::fs::read_to_string(path).expect("read malformed library"),
        original
    );
}
