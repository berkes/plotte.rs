use std::path::PathBuf;
use std::time::{Duration, Instant};

use config::logging::Timestamp;
use grbl::Event;

use crate::app::PlotterApp;

fn fixed_now() -> Timestamp {
    "2000-01-01T00:00:00.123456Z"
        .parse()
        .expect("valid fixed timestamp")
}

fn wait_for_artwork(app: &mut PlotterApp) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.has_artwork() {
        app.poll_loader();
        assert!(
            Instant::now() < deadline,
            "SVG load timed out: {:?}",
            app.console
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn plot_run_writes_expected_log_snapshot() {
    let dir = std::env::temp_dir().join(format!("plotte-rs-plot-log-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut app = PlotterApp::new();
    app.settings = config::JobSettings {
        logging_enabled: true,
        log_dir: Some(dir.clone()),
        ..Default::default()
    };
    app.start_logging_with_clock(fixed_now);

    let svg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("line.svg");
    app.open_svg(svg.clone());
    wait_for_artwork(&mut app);

    let line_count = app.build_layer_job(0, 0).expect("plot job").total_lines();
    app.start_queue();
    app.on_event(Event::JobStarted {
        total_lines: line_count,
    });
    app.on_event(Event::LayerStarted {
        index: 0,
        color: "#ff0000".into(),
    });
    app.on_event(Event::JobEnded {
        ok: true,
        message: "done".into(),
    });

    let files = std::fs::read_dir(&dir)
        .expect("read log directory")
        .map(|entry| entry.expect("log directory entry").path())
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1, "expected one plot log file");
    let path = &files[0];
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("plot-20000101-000000.123456.log")
    );

    let svg_display = svg.to_string_lossy().into_owned();
    let actual = std::fs::read_to_string(path)
        .expect("read plot log")
        .replace(&svg_display, "<SVG>");
    let expected = include_str!("../tests/snapshots/plot_log.snapshot")
        .replace("{line_count}", &line_count.to_string());
    assert_eq!(actual, expected);

    std::fs::remove_dir_all(dir).expect("remove test log dir");
}
