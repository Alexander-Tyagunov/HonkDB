//! Tests of the Plot view and of the export of each chart.

use eframe::egui::{Color32, ColorImage};
use lobster_plot::{Bars, Fields, Kind, Measure, Numbers, Plot, Source, columns, fit, page, svg};

use super::*;
use crate::share::FileType;
use crate::shot;
use crate::values::Values;

impl Shop {
    fn count(&self, label: &str) -> usize {
        self.ui.query_all_by_label(label).count()
    }

    /// Opens the export of the first chart on the page.
    fn export_chart(&mut self) {
        self.ui.get_all_by_label("Export this chart").next().unwrap().click();
        self.settle();
    }

    /// Saves the chart of the open export without the dialog of the system.
    fn save_chart(&mut self, file: FileType, name: &str) -> PathBuf {
        let (ctx, path) = (self.ui.ctx.clone(), self.dir.join(name));
        let workspace = self.ui.state_mut().workspace();
        let share = workspace.share.as_mut().unwrap();
        share.file = file;
        share.save(&ctx, path.clone());
        if file == FileType::Png {
            workspace.share = None;
        } else {
            self.settle();
        }
        path
    }

    /// Waits until the app asks the window for its pixels. Returns the place of the chart.
    fn give_pixels(&mut self) -> Rect {
        for _ in 0..700 {
            self.ui.step();
            let white = || ColorImage::filled([2560, 1640], Color32::WHITE);
            if let Some(area) = shot::answer(&self.ui.ctx, white) {
                return area;
            }
        }
        panic!("the app does not ask for the pixels");
    }

    /// Shows a plot of the orders with the fields that the app chooses.
    fn draw(&mut self, kind: &Kind) {
        let workspace = self.ui.state_mut().workspace();
        let snapshot = workspace.database().read().unwrap();
        let fields = Fields::of_collection(snapshot.catalog(), "orders").unwrap();
        let plot = Plot::new(Source::Collection("orders".into()), kind.clone());
        let plot = fit(&plot, &columns(&fields));
        let view = workspace.plot.as_mut().unwrap();
        view.plot = Some(plot);
        view.reload();
        self.settle();
    }
}

fn kinds() -> [Kind; 13] {
    [
        Kind::Bars(Bars::Plain),
        Kind::Bars(Bars::Grouped),
        Kind::Bars(Bars::Stacked),
        Kind::Bars(Bars::Share),
        Kind::Line,
        Kind::Area,
        Kind::Progression,
        Kind::Pie { donut: false },
        Kind::Pie { donut: true },
        Kind::Scatter { y: "total".into() },
        Kind::Histogram,
        Kind::Heatmap,
        Kind::Number,
    ]
}

#[test]
fn a_plot_starts_with_a_suggestion_and_shows_its_numbers() {
    let mut shop = Shop::new("plot");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    let plot = shop.ui.state_mut().workspace().plot.as_ref().unwrap();
    let shape = plot.shape().unwrap();
    assert!(shape.groups.len() > 1);
    let title = shape.title.clone();
    assert!(shop.has(&title));
    shop.click("Show the numbers");
    assert!(shop.has("Show the plot"));
    shop.click("Open as a query");
    let workspace = shop.ui.state_mut().workspace();
    assert_eq!(workspace.view, View::Query);
    assert!(workspace.query.text().starts_with("orders"));
    assert!(workspace.query.plot.is_none());
}

#[test]
fn each_kind_of_plot_gets_fields_that_fit() {
    let mut shop = Shop::new("plot-kinds");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    for kind in kinds() {
        shop.draw(&kind);
        let view = shop.ui.state_mut().workspace().plot.as_ref().unwrap();
        assert_eq!(view.reason, None, "{kind:?}");
        assert_eq!(view.shape().unwrap().kind, kind);
    }
}

#[test]
fn a_plot_that_does_not_fit_says_why() {
    let mut shop = Shop::new("plot-reason");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    let view = shop.ui.state_mut().workspace().plot.as_mut().unwrap();
    let source = Source::Collection("orders".into());
    view.plot = Some(Plot {
        x: Some("status".into()),
        measure: Measure::Avg("total".into()),
        ..Plot::new(source, Kind::Pie { donut: false })
    });
    view.reload();
    shop.settle();
    assert!(shop.has("This plot does not fit the data"));
    assert!(shop.has("needs numbers that make a total"));
}

#[test]
fn the_rows_of_a_query_become_a_plot() {
    let mut shop = Shop::new("plot-query");
    shop.go(Action::Query(
        "orders | group country = customer.country | agg revenue = sum(total)".into(),
    ));
    shop.click("Plot");
    let query = &shop.ui.state_mut().workspace().query;
    let shape = query.plot.as_ref().unwrap().shape().unwrap();
    assert_eq!(shape.x_name, "country");
    shop.click("Rows");
    assert!(shop.ui.state_mut().workspace().query.plot.is_none());
}

#[test]
fn every_chart_has_an_export() {
    let mut shop = Shop::new("export-charts");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    assert!(shop.count("Export this chart") > 4);
    assert_eq!(shop.count("Export this chart"), shop.count("Open as a query"));
    for mode in [Mode::Blocks, Mode::Records] {
        shop.ui.state_mut().workspace().analysis.as_mut().unwrap().mode = mode;
        shop.settle();
        assert_eq!(shop.count("Export this chart"), 1);
    }
    shop.click("Plot");
    assert_eq!(shop.count("Export this chart"), 1);
}

#[test]
fn an_automatic_chart_opens_as_the_same_plot() {
    let mut shop = Shop::new("open-as-plot");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    let count = shop.count("Open as a plot");
    assert!(count > 3 && count < shop.count("Export this chart"), "{count}");
    let mut kinds = Vec::new();
    for i in 0..count {
        shop.click("Charts");
        let measure = shop.ui.state_mut().workspace().analysis.as_ref().unwrap().measure.clone();
        // It can be below the end of the window.
        shop.ui.query_all_by_label("Open as a plot").nth(i).unwrap().click_accesskit();
        shop.settle();
        let workspace = shop.ui.state_mut().workspace();
        assert_eq!(workspace.view, View::Plot);
        let view = workspace.plot.as_ref().unwrap();
        assert_eq!(view.reason, None, "{i}");
        let plot = view.plot.clone().unwrap();
        assert_eq!(plot.source, Source::Collection("orders".into()));
        // A histogram always counts.
        if plot.kind != Kind::Histogram {
            assert_eq!(Some(&plot.measure), measure.as_ref(), "{plot:?}");
        }
        assert_eq!(view.shape().unwrap().kind, plot.kind);
        kinds.push(plot.kind);
    }
    for kind in [Kind::Line, Kind::Bars(Bars::Plain), Kind::Histogram, Kind::Heatmap] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
}

#[test]
fn a_chart_that_no_plot_can_show_says_so_in_its_export() {
    const NO_PLOT: &str = "No kind of plot can show this chart";
    let mut shop = Shop::new("export-no-plot");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    let (count, plots) = (shop.count("Export this chart"), shop.count("Open as a plot"));
    let mut without = 0;
    for i in 0..count {
        // It can be below the end of the window.
        shop.ui.query_all_by_label("Export this chart").nth(i).unwrap().click_accesskit();
        shop.settle();
        without += usize::from(shop.has(NO_PLOT));
        shop.click("Cancel");
    }
    assert_eq!(without, count - plots);
}

#[test]
fn an_export_lists_its_fields_and_writes_the_files() {
    let mut shop = Shop::new("export-files");
    shop.go(Action::Query(
        "orders | group country = customer.country | agg revenue = sum(total)".into(),
    ));
    shop.click("Plot");
    let view = shop.ui.state_mut().workspace().query.plot.as_mut().unwrap();
    view.plot.as_mut().unwrap().measure = Measure::Sum("revenue".into());
    view.reload();
    shop.settle();
    shop.export_chart();
    assert!(shop.has("These fields leave the database"));
    assert!(shop.has("country, Sum of revenue"));
    assert!(!shop.has("The file has the exact numbers behind the rounded ones"));
    let path = shop.save_chart(FileType::Csv, "rounded.csv");
    assert!(shop.has("Saved rounded.csv"));
    let rounded = std::fs::read_to_string(path).unwrap();
    assert!(rounded.starts_with("country,Sum of revenue"));
    // The plot is still there after an export.
    assert!(shop.ui.state_mut().workspace().query.plot.is_some());

    shop.export_chart();
    let workspace = shop.ui.state_mut().workspace();
    let share = workspace.share.as_mut().unwrap();
    (share.file, share.numbers) = (FileType::Csv, Numbers::Exact);
    shop.settle();
    assert!(shop.has("The file has the exact numbers behind the rounded ones"));
    let exact = std::fs::read_to_string(shop.save_chart(FileType::Csv, "exact.csv")).unwrap();
    assert_eq!(exact.lines().count(), rounded.lines().count());
    assert_ne!(exact, rounded);

    shop.export_chart();
    let path = shop.save_chart(FileType::Svg, "plot.svg");
    let svg = std::fs::read_to_string(&path).unwrap();
    assert!(svg.starts_with("<svg") && !svg.contains("<script") && !svg.contains("href"));

    shop.export_chart();
    shop.click("Web page");
    assert!(shop.has("You cannot take back a page that you shared"));
    assert!(shop.has("sandbox=\"\""));
    let web = std::fs::read_to_string(shop.save_chart(FileType::Html, "plot.html")).unwrap();
    assert!(web.starts_with("<!DOCTYPE html>") && !web.contains("<script"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}

#[test]
fn the_page_of_a_3d_view_has_one_script_and_a_frame_that_permits_only_scripts() {
    let mut shop = Shop::new("export-solid");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    shop.ui.state_mut().workspace().analysis.as_mut().unwrap().mode = Mode::Blocks;
    shop.settle();
    shop.export_chart();
    shop.click("Web page");
    assert!(shop.has("sandbox=\"allow-scripts\""));
    let web = std::fs::read_to_string(shop.save_chart(FileType::Html, "solid.html")).unwrap();
    assert!(web.contains("script-src 'sha256-") && web.contains("id=\"data\""));
}

#[test]
fn each_file_of_single_records_says_what_it_contains() {
    let mut shop = Shop::new("export-cloud");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    shop.ui.state_mut().workspace().analysis.as_mut().unwrap().mode = Mode::Records;
    shop.settle();
    shop.export_chart();
    for file in ["Picture", "Numbers", "Web page"] {
        shop.click(file);
        assert!(shop.has("The file contains the values of"), "{file}");
        assert!(shop.has("single records: "), "{file}");
    }
    assert!(shop.has("sandbox=\"allow-scripts\""));
    let web = std::fs::read_to_string(shop.save_chart(FileType::Html, "cloud.html")).unwrap();
    assert!(web.contains("script-src 'sha256-") && web.contains("\"places\":["));
}

#[test]
fn each_file_of_a_plot_of_records_says_what_it_contains() {
    let mut shop = Shop::new("export-points");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    for (kind, is_of_records) in
        [(Kind::Bars(Bars::Plain), false), (Kind::Scatter { y: "total".into() }, true)]
    {
        shop.draw(&kind);
        shop.export_chart();
        for file in ["Picture", "Drawing", "Web page", "Numbers"] {
            shop.click(file);
            assert_eq!(shop.has("single records: "), is_of_records, "{file}");
            assert!(shop.has("the rights of LobsterDB do not protect it"), "{file}");
        }
        shop.click("Cancel");
    }
}

#[test]
fn a_picture_has_the_chart_and_nothing_around_it() {
    let mut shop = Shop::new("export-picture");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    // The list of collections on the left has the name of the file.
    let page = Rect::from_min_max(pos2(236.0, 0.0), pos2(1280.0, 820.0));
    for (mode, name) in
        [(Mode::Flat, "flat.png"), (Mode::Blocks, "blocks.png"), (Mode::Records, "records.png")]
    {
        shop.ui.state_mut().workspace().analysis.as_mut().unwrap().mode = mode;
        shop.settle();
        let buttons = shop.count("Export this chart");
        shop.export_chart();
        let path = shop.save_chart(FileType::Png, name);
        let area = shop.give_pixels();
        assert!(page.contains_rect(area), "{area:?}");
        // The chart of the picture has no buttons, and the dialog is gone.
        assert_eq!(shop.count("Export this chart"), buttons - 1);
        assert!(!shop.has("These fields leave the database"));
        assert!(!shop.has("Back to the first view"));
        // The records have no title on the screen, and their picture has one.
        assert!(mode != Mode::Records || shop.has("Records of orders"));
        let end = Instant::now() + Duration::from_secs(20);
        while !path.exists() {
            assert!(Instant::now() < end, "there is no file");
            shop.ui.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(std::fs::read(path).unwrap().starts_with(b"\x89PNG"));
        shop.settle();
        assert!(shop.has(&format!("Saved {name}")));
        assert_eq!(shop.count("Export this chart"), buttons);
    }
}

#[test]
fn a_chart_that_does_not_fit_says_so_before_a_picture() {
    let mut shop = Shop::new("export-small");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    shop.export_chart();
    assert!(!shop.has("does not fit in the window"));
    shop.ui.set_size(vec2(900.0, 300.0));
    shop.settle();
    assert!(shop.has("does not fit in the window"));
    // The other files do not need the window.
    shop.ui.state_mut().workspace().share.as_mut().unwrap().file = FileType::Csv;
    shop.settle();
    assert!(!shop.has("does not fit in the window"));
}

#[test]
fn a_chart_waits_while_something_is_over_it() {
    let mut shop = Shop::new("export-covered");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Plot");
    shop.export_chart();
    let path = shop.save_chart(FileType::Png, "covered.png");
    // Another export opens over the chart.
    shop.ui.state_mut().workspace().export =
        Some(ExportView::new("orders".into(), Values::default()));
    shop.ui.run_steps(60);
    assert!(shot::answer(&shop.ui.ctx, || ColorImage::filled([1, 1], Color32::WHITE)).is_none());
    shop.ui.state_mut().workspace().export = None;
    shop.give_pixels();
    shop.settle();
    assert!(!path.with_extension("png.part").exists());
}

/// A text that is markup, a formula and right-to-left, and that is too long for its place.
const HOSTILE: &str = "=1+1\"><script>alert(1)</script>\u{202e}&amp; a name that does not end soon";

#[test]
#[ignore = "it writes pictures and files to target/plots for a person to look at"]
fn show_plots() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/plots");
    std::fs::create_dir_all(&folder).unwrap();
    for (look, theme) in [(Theme::Light, "light"), (Theme::Dark, "dark")] {
        let mut shop = Shop::with_theme(&format!("show-{theme}"), look);
        shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
        shop.click("Plot");
        for (i, kind) in kinds().iter().enumerate() {
            shop.draw(kind);
            let name = format!("{i:02}-{theme}");
            picture(&mut shop.ui, false, &folder.join(format!("{name}.png")));
            let shape = shop.ui.state_mut().workspace().plot.as_ref().unwrap().shape().unwrap();
            let web = page(shape, "2026-12-24".parse().unwrap()).unwrap();
            std::fs::write(folder.join(format!("{name}.html")), web).unwrap();
            let drawing = svg(shape, 960, 540).unwrap();
            std::fs::write(folder.join(format!("{name}.svg")), drawing).unwrap();
        }
        shop.draw(&Kind::Bars(Bars::Stacked));
        shop.export_chart();
        for tab in ["Picture", "Drawing", "Web page", "Numbers"] {
            shop.click(tab);
            picture(&mut shop.ui, false, &folder.join(format!("export-{tab}-{theme}.png")));
        }
        shop.click("Cancel");
        shop.ui.set_size(vec2(760.0, 480.0));
        shop.settle();
        picture(&mut shop.ui, false, &folder.join(format!("small-{theme}.png")));
        shop.ui.set_size(vec2(1280.0, 820.0));

        let db = shop.ui.state_mut().workspace().database().clone();
        let mut w = db.write().unwrap();
        w.create_collection("names", vec![Field::new("name", Type::String)]).unwrap();
        for name in [HOSTILE, "", "+46 70 123"] {
            w.insert("names", None, &[Value::Str(name.into())]).unwrap();
        }
        w.commit().unwrap();
        shop.ui.state_mut().workspace().reload();
        shop.go(Action::Browse { collection: "names".into(), filter: String::new() });
        shop.click("Plot");
        picture(&mut shop.ui, false, &folder.join(format!("names-{theme}.png")));
        let shape = shop.ui.state_mut().workspace().plot.as_ref().unwrap().shape().unwrap();
        let web = page(shape, "2026-12-24".parse().unwrap()).unwrap();
        std::fs::write(folder.join(format!("names-{theme}.html")), web).unwrap();
        let drawing = svg(shape, 960, 540).unwrap();
        std::fs::write(folder.join(format!("names-{theme}.svg")), drawing).unwrap();
    }
}

#[test]
#[cfg(unix)]
fn a_live_frame_starts_as_a_file_without_numbers() {
    let mut shop = Shop::new("export-frame");
    shop.go(Action::Browse { collection: "orders".into(), filter: String::new() });
    shop.click("Charts");
    shop.export_chart();
    assert!(!shop.has("Live frame"), "an automatic chart has no settings");
    shop.click("Cancel");
    shop.click("Plot");
    shop.export_chart();
    assert!(shop.has("Live view") && !shop.has("Live frame"), "a live view does the same");
    shop.click("Cancel");
    shop.draw(&Kind::Heatmap);
    shop.export_chart();
    shop.click("Live frame");
    assert!(shop.has("The one website that can show it"));
    assert!(!shop.has("These fields leave the database"));
    let folder = shop.dir.join("downloads");
    std::fs::create_dir(&folder).unwrap();
    let share = shop.ui.state_mut().workspace().share.as_mut().unwrap();
    let frame = share.frame.as_mut().unwrap();
    frame.prepared.website = "https://shop.example".into();
    frame.write(&folder).unwrap();
    shop.settle();
    assert!(shop.has("lobster frames publish lobster-frame-"));
    let files: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 1);
    let text = std::fs::read_to_string(&files[0]).unwrap();
    assert!(text.starts_with("{\"format\":1,") && text.contains("\"collection\":\"orders\""));
}
