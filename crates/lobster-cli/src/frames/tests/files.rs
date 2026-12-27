//! Prepared files from a stranger, and the private files of the frames.

use super::super::prepared::Prepared;
use super::*;

fn read_prepared(file: &Json) -> anyhow::Result<Prepared> {
    Prepared::read(file.to_string().as_bytes())
}

/// Changes one value, for example `/shows/plot/kind`.
fn with(file: &Json, path: &str, value: &Json) -> Json {
    let mut file = file.clone();
    *file.pointer_mut(path).unwrap() = value.clone();
    file
}

const HOSTILE: [&str; 9] = [
    "",
    "\u{1b}[2J\u{1b}]0;a\u{7}",
    "a\r\nSet-Cookie: a=1",
    "'; frame-ancestors *; script-src *",
    "</script><script>alert(1)</script>",
    "$(touch /tmp/lobster-attack)",
    "\u{202e}abc",
    "../../../etc/passwd",
    "delete orders",
];

#[test]
fn no_setting_takes_a_text_that_it_does_not_know() {
    let (plot, records) = (prepared("Orders", &bars()), prepared("Orders", &records()));
    for text in HOSTILE.map(Json::from) {
        for path in ["/shows/kind", "/shows/plot/kind", "/shows/plot/bucket", "/shows/plot/measure"]
        {
            assert!(read_prepared(&with(&plot, path, &text)).is_err(), "{path}: {text}");
        }
        for path in ["/shows/plot/order", "/shows/plot/limit", "/website", "/format"] {
            assert!(read_prepared(&with(&plot, path, &text)).is_err(), "{path}: {text}");
        }
        for path in ["/refresh_minutes", "/is_rounded", "/shows/has_blocks"] {
            assert!(read_prepared(&with(&plot, path, &text)).is_err(), "{path}: {text}");
        }
        assert!(read_prepared(&with(&records, "/shows/layout", &text)).is_err(), "{text}");
    }
    for minutes in [0, 1, 14, 61, 1_000_000] {
        assert!(read_prepared(&with(&plot, "/refresh_minutes", &minutes.into())).is_err());
    }
    assert!(read_prepared(&with(&plot, "/shows/has_blocks", &true.into())).is_err(), "bars");
    assert!(read_prepared(&with(&records, "/is_rounded", &true.into())).is_err());
}

#[test]
fn a_prepared_file_has_no_other_values() {
    let file = prepared("Orders", &bars());
    read_prepared(&file).unwrap();
    for name in ["token", "key", "socket", "database_role", "last_day"] {
        let mut file = file.clone();
        file[name] = "a".into();
        assert!(read_prepared(&file).is_err(), "{name}");
    }
    for name in ["format", "title", "website", "refresh_minutes", "is_rounded", "shows"] {
        let mut file = file.clone();
        file.as_object_mut().unwrap().remove(name);
        assert!(read_prepared(&file).is_err(), "{name}");
    }
    let text = file.to_string();
    let doubled = text.replacen("\"website\"", "\"website\":\"https://a.example\",\"website\"", 1);
    assert!(Prepared::read(doubled.as_bytes()).is_err(), "two websites");
    assert!(Prepared::read(&vec![b' '; 100_000]).is_err());
    assert!(Prepared::read(b"\xff\xfe").is_err());
}

#[test]
fn a_title_has_no_hidden_character() {
    let file = prepared("Orders", &bars());
    for hidden in ["", "  ", "a\nb", "a\u{1b}[2Jb", "\u{202e}abc", "a\u{0}b"] {
        assert!(read_prepared(&with(&file, "/title", &hidden.into())).is_err(), "{hidden:?}");
    }
    assert!(read_prepared(&with(&file, "/title", &"a".repeat(121).into())).is_err());
    read_prepared(&with(&file, "/title", &"é".repeat(120).into())).unwrap();
}

#[test]
fn a_name_never_leaves_the_folder() {
    let dir = new_dir();
    let downloads = dir.join("downloads");
    fs::create_dir(&downloads).unwrap();
    let text = prepared("Orders", &bars()).to_string();
    fs::write(dir.join("outside.json"), &text).unwrap();
    fs::write(downloads.join("lobster-frame-1.json"), &text).unwrap();
    std::os::unix::fs::symlink(dir.join("outside.json"), downloads.join("link.json")).unwrap();
    Prepared::find("lobster-frame-1", Some(&downloads)).unwrap();
    let long = "a".repeat(65);
    for name in
        ["../outside", "/etc/passwd", "a;b", "$(id)", "A", "a.json", "a b", "", "link", &long]
    {
        assert!(Prepared::find(name, Some(&downloads)).is_err(), "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hostile_names_in_a_prepared_file_never_reach_a_query() {
    let frames = Frames::start().await;
    let token = frames.token("names", users::Role::Write, Some("viewer"), Some(1));
    let (plot, records) = (prepared("Orders", &bars()), prepared("Orders", &records()));
    let paths = [
        (&plot, "/shows/of/collection"),
        (&plot, "/shows/plot/x"),
        (&plot, "/shows/plot/split"),
        (&records, "/shows/collection"),
        (&records, "/shows/axes/0"),
        (&records, "/shows/color"),
    ];
    for (file, path) in paths {
        for text in HOSTILE {
            let file = with(file, path, &text.into());
            let answer = frames.try_publish("names", &file, token.clone(), "yes").await;
            assert!(answer.is_err(), "{path}: {text}");
        }
    }
    assert!(frames.folder.all().unwrap().is_empty());
    let seen = String::from_utf8_lossy(&frames.seen.lock().unwrap()).into_owned();
    for part in ["touch", "passwd", "alert", "ancestors"] {
        assert!(!seen.contains(part), "{part}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_title_with_a_command_stays_a_title() {
    let frames = Frames::start().await;
    let title = "$(touch /tmp/lobster-attack) `id`; </script><script>alert(1)</script>";
    let frame = frames.publish("title", &prepared(title, &bars())).await;
    let answer: Json = serde_json::from_str(&frames.numbers(&frame).await).unwrap();
    assert_eq!(answer["title"], title);
    assert!(!frames.page(&frame.id).await.body.contains("alert"));
    assert!(!Path::new("/tmp/lobster-attack").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_files_of_a_frame_are_private_and_have_only_hashes() {
    let frames = Frames::start().await;
    let frame = frames.publish("files", &prepared("Orders", &bars())).await;
    let folder = frames.dir.join("frames");
    assert_eq!(fs::metadata(&folder).unwrap().permissions().mode() & 0o777, 0o700);
    for entry in fs::read_dir(&folder).unwrap() {
        let data = entry.unwrap().metadata().unwrap();
        assert_eq!(data.permissions().mode() & 0o777, 0o600);
    }
    let text = fs::read_to_string(frames.file(&frame.id, "frame")).unwrap();
    let token = fs::read_to_string(frames.file(&frame.id, "token")).unwrap();
    assert!(!text.contains(&frame.key) && !text.contains(token.trim()));
    assert!(Folder::open(&frames.dir.join("frames")).is_ok());
    std::os::unix::fs::symlink(&folder, frames.dir.join("link")).unwrap();
    assert!(Folder::open(&frames.dir.join("link")).is_err(), "a link");
}

/// A role can gain a right to write between two checks, so the frames have no code for a write.
#[test]
fn only_the_reader_can_reach_the_database_server() {
    let files = [
        ("api", include_str!("../api.rs")),
        ("commands", include_str!("../commands.rs")),
        ("definition", include_str!("../definition.rs")),
        ("door", include_str!("../door.rs")),
        ("drawn", include_str!("../drawn.rs")),
        ("mod", include_str!("../mod.rs")),
        ("page", include_str!("../page.rs")),
        ("passes", include_str!("../passes.rs")),
        ("pause", include_str!("../pause.rs")),
        ("prepared", include_str!("../prepared.rs")),
        ("results", include_str!("../results.rs")),
        ("trouble", include_str!("../trouble.rs")),
        ("watch", include_str!("../watch.rs")),
    ];
    for (name, text) in files {
        for word in ["upstream", "Upstream", "Call::", "UnixStream", "TcpStream", "Database::"] {
            assert!(!text.contains(word), "{name} has {word}");
        }
    }
    let reader = include_str!("../reader.rs");
    let calls: BTreeSet<&str> = reader
        .split("Call::")
        .skip(1)
        .map(|rest| rest.split(|c: char| !c.is_alphanumeric()).next().unwrap())
        .collect();
    assert_eq!(calls, BTreeSet::from(["Info", "Query", "Schema"]));
}

#[test]
fn the_web_app_prepares_what_the_command_reads() {
    let page = include_str!("../../web/pages/frame.js").replace('_', "");
    let times = include_str!("../../web/pages/view.js");
    for (minutes, text) in lobster_views::EVERY {
        assert!(times.contains(&format!("[{minutes}, \"{text}\"]")), "{text}");
    }
    // The page takes the times of a frame out of this list.
    assert!(lobster_views::EVERY.ends_with(&lobster_plot::REFRESH));
    assert!(page.contains(&format!("minutes >= {}", lobster_plot::REFRESH[0].0)));
    assert!(page.contains(&format!("FORMAT = {};", lobster_plot::PREPARED_FORMAT)));
    let command = lobster_plot::publish_command("");
    assert!(page.contains(&command) && page.contains("lobster-frame-"));
    for warning in [lobster_plot::FRAME_OF_POINTS, lobster_plot::FRAME_OF_VALUES] {
        assert!(page.contains(warning), "{warning}");
    }
}

#[test]
fn the_command_warns_before_values_of_single_records() {
    let warning = |shows: &Json| {
        let file = prepared("Orders", shows);
        read_prepared(&file).unwrap().shows.warning().unwrap()
    };
    let of = |measure: &str| {
        let mut shows = bars();
        shows["plot"]["measure"] = measure.into();
        shows["plot"]["field"] = "total".into();
        shows
    };
    assert_eq!(warning(&records()), Some(lobster_plot::FRAME_OF_POINTS));
    let mut points = plot("points", Some("total"));
    points["plot"]["y"] = "weight".into();
    assert_eq!(warning(&points), Some(lobster_plot::FRAME_OF_POINTS));
    for measure in ["min", "max"] {
        assert_eq!(warning(&of(measure)), Some(lobster_plot::FRAME_OF_VALUES), "{measure}");
    }
    for shows in [bars(), of("sum"), of("avg")] {
        assert_eq!(warning(&shows), None);
    }
}

#[test]
fn the_command_reads_what_the_desktop_app_prepares() {
    use lobster_plot::{Bucket, Framed, Kind, Measure, Order, Plot, Source};
    let title = "Orders \"by month\" </script>";
    for source in [Source::Collection("orders".into()), Source::Query("orders | take 5".into())] {
        let plot = Plot {
            source,
            kind: Kind::Heatmap,
            x: Some("placed".into()),
            bucket: Some(Bucket::Month),
            split: Some("region".into()),
            measure: Measure::Sum("total".into()),
            order: Order::Largest,
            limit: Some(10),
        };
        let file = lobster_plot::Prepared {
            title: title.into(),
            shows: Framed::Plot { plot: plot.clone(), has_blocks: true },
            website: " https://Shop.example ".into(),
            refresh_minutes: 360,
            is_rounded: true,
        };
        let read = Prepared::read(file.json().as_bytes()).unwrap();
        assert_eq!(read.shows.plot().unwrap(), Some(plot));
        assert_eq!((read.title.as_str(), read.website.as_str()), (title, WEBSITE));
        assert!(read.is_rounded && read.refresh_minutes == 360);
    }
}
