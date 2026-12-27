//! Imports of files with several tabs, and exports.
#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

#[path = "../../test_dir.rs"]
mod test_dir;

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;

use lobster_core::{Database, Params, QueryOptions, Value, Zone};
use lobster_import::{Export, FileKind, Recipe, Step, Tab, read_tabs, suggest};
use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};
use test_dir::TestDir;

struct Dir(TestDir);

impl Dir {
    fn new(name: &str) -> Self {
        Self(TestDir::new(name))
    }

    fn file(&self, name: &str, content: impl AsRef<[u8]>) -> Vec<Tab> {
        fs::write(self.0.join(name), content).unwrap();
        read_tabs(&self.0.join(name)).unwrap()
    }

    fn database(&self) -> Database {
        Database::create(self.0.join("db.lobster")).unwrap()
    }
}

fn query(db: &Database, text: &str) -> Vec<String> {
    let rows = db.query(text, &QueryOptions::default()).unwrap().rows;
    let line = |row: &Vec<Value<'_>>| row.iter().map(ToString::to_string).collect::<Vec<_>>();
    rows.iter().map(|row| line(row).join(" ")).collect()
}

fn import(db: &Database, tabs: &[Tab], recipe: &str) -> Result<(), String> {
    let recipe = Recipe::read(recipe).map_err(|e| e.to_string())?;
    let tables = recipe.tables(tabs, db.read().unwrap().catalog().zone().unwrap());
    let run = tables.and_then(|tables| recipe.run(db, tables, |_| true));
    run.map(drop).map_err(|e| e.to_string())
}

/// A workbook as people make them: titles above the table, merged cells and notes.
fn shop(path: &Path) {
    let mut book = Workbook::new();
    let date = Format::new().set_num_format("dd/mm/yyyy");

    let orders = book.add_worksheet().set_name("Orders 2026").unwrap();
    orders.write(0, 0, "Orders of the shop").unwrap();
    for (i, name) in ["Order No", "Customer", "Placed", "Total", "Status"].iter().enumerate() {
        orders.write(2, i as u16, *name).unwrap();
    }
    for row in 0..30_u32 {
        let line = row + 3;
        orders.write(line, 0, format!("A-{row:03}")).unwrap();
        orders.write(line, 1, format!("c{}@example.com", row % 6)).unwrap();
        let day = ExcelDateTime::from_ymd(2026, 3, (row % 28 + 1) as u8).unwrap();
        orders.write_with_format(line, 2, &day, &date).unwrap();
        orders.write(line, 3, format!("$1,{row:03}.50")).unwrap();
        orders.write(line, 4, ["paid", "open", " paid"][row as usize % 3]).unwrap();
    }

    let customers = book.add_worksheet().set_name("Customers").unwrap();
    for (i, name) in ["Email", "Name", "Region"].iter().enumerate() {
        customers.write(0, i as u16, *name).unwrap();
    }
    for row in 0..6_u32 {
        customers.write(row + 1, 0, format!("c{row}@example.com")).unwrap();
        customers.write(row + 1, 1, format!("Customer {row}")).unwrap();
    }
    customers.merge_range(1, 2, 3, 2, "North", &Format::new()).unwrap();
    customers.merge_range(4, 2, 6, 2, "South", &Format::new()).unwrap();

    book.add_worksheet().set_name("Notes").unwrap();
    let hidden = book.add_worksheet().set_name("Old prices").unwrap();
    hidden.write(0, 0, "price").unwrap();
    hidden.set_hidden(true);
    book.save(path).unwrap();
}

#[test]
fn a_workbook_becomes_linked_collections() {
    let dir = Dir::new("workbook");
    let path = dir.0.join("shop.xlsx");
    shop(&path);
    let tabs = read_tabs(&path).unwrap();
    // A hidden and an empty sheet are left out.
    assert_eq!(tabs.iter().map(|t| &t.name[..]).collect::<Vec<_>>(), ["Orders 2026", "Customers"]);
    assert_eq!(tabs[0].header, 3);

    let db = dir.database();
    let suggestion = suggest(&tabs, db.read().unwrap().catalog()).unwrap();
    let text = suggestion.recipe.to_string();
    let expected = "tab \"Orders 2026\"\n\
        header 3\n\
        trim\n\
        number total\n\
        cast status to choice\n\
        link customer to customers by email\n\
        into orders_2026\n\
        \n\
        tab \"Customers\"\n\
        into customers\n";
    assert_eq!(text, expected);
    assert_eq!(Recipe::read(&text).unwrap(), suggestion.recipe);

    import(&db, &tabs, &text).unwrap();
    assert_eq!(query(&db, "customers | group region | agg count()"), ["North 3", "South 3"]);
    let first = "orders_2026 | select order_no, customer.name, placed, total, status | take 2";
    let expected =
        ["A-000 Customer 0 2026-03-01 1000.5 paid", "A-001 Customer 1 2026-03-02 1001.5 open"];
    assert_eq!(query(&db, first), expected);
    db.check().unwrap();
}

#[test]
fn a_second_import_updates_records() {
    let dir = Dir::new("update");
    let db = dir.database();
    let recipe =
        "tab \"people\"\nlink boss to people by email or empty\nupdate by email\ninto people";
    let first = "email,name,boss\na@x.org,Ann,\nb@x.org,Bo,a@x.org\n";
    import(&db, &dir.file("people.csv", first), recipe).unwrap();
    let second = "email,name,boss\nc@x.org,Cy,b@x.org\nb@x.org,Bob,c@x.org\nd@x.org,Di,nobody\n";
    import(&db, &dir.file("people.csv", second), recipe).unwrap();
    let people = query(&db, "people | select id, name, boss.name | sort id");
    assert_eq!(people, ["1 Ann null", "2 Bob Cy", "3 Cy Bob", "4 Di null"]);

    // The export has the ids, so the changed file can come back.
    import(&db, &dir.file("edit.csv", "id,name\n1,Anna\n9,Eve\n"), "update by id\ninto people")
        .unwrap();
    let people = query(&db, "people | select id, email, name | where id in (1, 9) | sort id");
    assert_eq!(people, ["1 a@x.org Anna", "9 null Eve"]);
    db.check().unwrap();
}

#[test]
fn an_error_names_its_place_and_changes_nothing() {
    let dir = Dir::new("errors");
    let db = dir.database();
    let tabs = dir.file("orders.csv", "number,customer,total\n1,x,5\n2,y,six\n");
    for (recipe, error) in [
        ("into", "line 1 of the recipe: the line ends before a word"),
        ("trim\nfly away\ninto orders", "line 2 of the recipe: "),
        ("rename nubmer to id\ninto orders", "did you mean 'number'"),
        ("number total\ninto orders", "row 2: 'six' is not a number"),
        ("link customer to customers by name\ninto orders", "customers"),
        ("tab \"Order\"\ninto orders", "tab"),
        ("where total\ninto orders", "not a condition"),
        ("set a = customers.x\ninto orders", "customers"),
    ] {
        let message = import(&db, &tabs, recipe).unwrap_err();
        assert!(message.contains(error), "{recipe}: {message}");
        assert!(db.read().unwrap().catalog().collections.is_empty(), "{recipe}");
    }
}

#[test]
fn all_steps_work_together() {
    let dir = Dir::new("steps");
    let db = dir.database();
    let csv = "Full Name;City;Zip;Price;Amount;When;Junk;Paid\n\
        Ann Lee;Paris;01000;1.234,50 €;2;31.12.2025 18:30;x;yes\n\
        Bo Ek;Oslo;02000;3,00 €;1;01.02.2026 08:00;y;no\n\
        Bo Ek;Oslo;02000;3,00 €;1;01.02.2026 08:00;y;no\n\
        Cy;Rome;03000;;5;02.02.2026 09:15;z;no\n";
    let recipe = "\
        # A file of a German program.\n\
        drop junk\n\
        split full_name by \" \" into first, last\n\
        join city, zip by \", \" into address\n\
        number price with comma\n\
        date when as d.m.y\n\
        cast paid to bool\n\
        cast amount to int\n\
        where price > 0\n\
        dedupe by first, last\n\
        set total = price * amount\n\
        rename when to placed\n\
        replace address \"Oslo, 02000\" with \"Oslo\"\n\
        index placed\n\
        into sales\n";
    import(&db, &dir.file("sales.csv", csv), recipe).unwrap();
    let sales = "sales | select first, last, address, placed, paid, total";
    let expected = [
        "Ann Lee Paris, 01000 2025-12-31T18:30:00Z true 2469",
        "Bo Ek Oslo 2026-02-01T08:00:00Z false 3",
    ];
    assert_eq!(query(&db, sales), expected);
}

#[test]
fn encodings_and_separators_are_found() {
    let dir = Dir::new("text");
    let name = |tabs: Vec<Tab>| {
        let source = tabs[0].source(tabs[0].header).unwrap();
        (source.names.join("+"), source.rows[0][1].as_str().unwrap().to_owned())
    };
    let expected = ("id+name".to_owned(), "Zoë, the 1st".to_owned());
    assert_eq!(name(dir.file("a.csv", "id;name\n1;Zoë, the 1st\n")), expected);
    assert_eq!(name(dir.file("b.csv", "\u{feff}id,name\n1,\"Zoë, the 1st\"\n")), expected);
    assert_eq!(name(dir.file("c.txt", b"id\tname\n1\tZo\xeb, the 1st\n")), expected);
    let wide = "\u{feff}id|name\n1|Zoë, the 1st\n".encode_utf16().flat_map(u16::to_le_bytes);
    assert_eq!(name(dir.file("d.csv", wide.collect::<Vec<u8>>())), expected);
}

#[test]
fn two_possible_orders_of_a_date_give_a_note() {
    let dir = Dir::new("dates");
    let tabs = dir.file("a.csv", "n,day\n1,1/2/2026\n2,3/4/2026\n");
    let suggestion = suggest(&tabs, dir.database().read().unwrap().catalog()).unwrap();
    assert_eq!(suggestion.recipe.tabs[0].steps[0].to_string(), "date day as month/day/year");
    assert!(suggestion.notes[0].text.contains("two possible orders"));

    let tabs =
        dir.file("b.csv", "n,day,code,weight\n1,1/2/2026,1 234,5 kg\n2,13/4/2026,2 345,6 g\n");
    let db = Database::create(dir.0.join("b.lobster")).unwrap();
    let suggestion = suggest(&tabs, db.read().unwrap().catalog()).unwrap();
    let steps: Vec<_> = suggestion.recipe.tabs[0].steps.iter().map(Step::to_string).collect();
    assert_eq!(steps, ["date day as day.month.year"]);
    assert!(suggestion.notes.is_empty());
}

#[test]
fn a_recipe_adds_only_the_fields_that_it_names() {
    let dir = Dir::new("new-fields");
    let db = dir.database();
    import(&db, &dir.file("a.csv", "email,name\na@x.org,Ann\n"), "into people").unwrap();
    let tabs = dir.file("b.csv", "email,name,phone,age\nb@x.org,Bo,+46 70,41\nc@x.org,Cy,,\n");

    let recipe = Recipe::read("into people").unwrap();
    let tables = recipe.tables(&tabs, db.read().unwrap().catalog().zone().unwrap()).unwrap();
    let missing = recipe.tabs[0].missing_fields(&tables[0], db.read().unwrap().catalog());
    let shown: Vec<_> = missing
        .iter()
        .map(|field| (field.name.as_str(), field.ty.to_string(), field.example.as_deref()))
        .collect();
    assert_eq!(
        shown,
        [("phone", "string".to_owned(), Some("+46 70")), ("age", "int".to_owned(), Some("41"))]
    );
    // Without the line, or with only one of the fields, nothing changes.
    for recipe in ["into people", "into people\nnew fields phone"] {
        import(&db, &tabs, recipe).unwrap_err();
        let fields = db.read().unwrap().catalog().collection("people").unwrap().fields.len();
        assert_eq!((fields, query(&db, "people").len()), (2, 1), "{recipe}");
    }
    let line = "into people\nnew fields phone, age";
    let kept = Recipe::read(line).unwrap();
    assert_eq!(kept.tabs[0].new_fields, ["phone", "age"]);
    assert_eq!(Recipe::read(&kept.to_string()).unwrap(), kept);
    import(&db, &tabs, line).unwrap();
    // The same recipe works again, now without a new field.
    import(&db, &dir.file("c.csv", "email,phone,age\nd@x.org,1,2\n"), line).unwrap();
    assert_eq!(
        query(&db, "people | sort id | select name, phone, age"),
        ["Ann null null", "Bo +46 70 41", "Cy null null", "null 1 2"]
    );
    db.check().unwrap();
}

#[test]
fn a_title_that_is_no_permitted_name_gets_another_one() {
    let dir = Dir::new("titles");
    let db = dir.database();
    import(&db, &dir.file("a.csv", "name,True,NULL,not\nAnn,1,2,3\n"), "into people").unwrap();
    let snapshot = db.read().unwrap();
    let names = snapshot.catalog().collection("people").unwrap().fields.iter();
    let names: Vec<_> = names.map(|field| field.name.to_lowercase()).collect();
    assert_eq!(names.len(), 4);
    assert!(
        !names.iter().any(|name| ["true", "null", "not"].contains(&name.as_str())),
        "{names:?}"
    );
}

#[test]
fn exports_can_be_imported_again() {
    let dir = Dir::new("export");
    let db = dir.database();
    let csv = "name,price,day,at,ok\n\
        =1+1,5.25,2026-01-02,2026-01-02T03:04:05Z,true\n\
        \"a, \"\"b\"\"\",-7.00,,,false\n\
        +46 70 123,12345678901234567.89,1850-01-01,,\n";
    import(&db, &dir.file("things.csv", csv), "into things").unwrap();
    let all = "things | select name, price, day, at, ok | sort name";
    let snapshot = db.read().unwrap();
    for kind in FileKind::ALL {
        let path = dir.0.join(format!("out.{kind}"));
        let export = Export {
            query: "things".into(),
            params: Params::default(),
            zone: None,
            steps: Vec::new(),
            kind,
        };
        let file = File::create(&path).unwrap();
        assert_eq!(export.run(&snapshot, file, |_| true).unwrap(), 3);

        let copy = Database::create(dir.0.join(format!("{kind}.lobster"))).unwrap();
        let recipe = "cast price to decimal\nreplace name \"'=1+1\" with \"=1+1\"\n\
            cast day to date\ncast at to timestamp\ncast ok to bool\ninto things";
        import(&copy, &read_tabs(&path).unwrap(), recipe).unwrap();
        let (old, new) = (query(&db, all), query(&copy, all));
        let trim = |rows: Vec<String>| rows.join("\n").replace("-7.00", "-7");
        assert_eq!(trim(new), trim(old), "{kind}");
    }
}

/// WEB-22
#[test]
fn a_text_with_another_separator_comes_back_and_is_never_a_formula_in_excel() {
    let dir = Dir::new("separators");
    let db = dir.database();
    let json = r#"[{"note":"a;=1+1","city":"Oslo"},{"note":"a\t=1+1;b","city":"c;\"=1+1\""}]"#;
    import(&db, &dir.file("notes.json", json), "into notes").unwrap();
    let all = "notes | select note, city | sort note";
    for kind in [FileKind::Csv, FileKind::Excel] {
        let path = dir.0.join(format!("out.{kind}"));
        let export = Export {
            query: "notes | select note, city".into(),
            params: Params::default(),
            zone: None,
            steps: Vec::new(),
            kind,
        };
        export.run(&db.read().unwrap(), File::create(&path).unwrap(), |_| true).unwrap();
        let copy = Database::create(dir.0.join(format!("{kind}.lobster"))).unwrap();
        import(&copy, &read_tabs(&path).unwrap(), "into notes").unwrap();
        assert_eq!(query(&copy, all), query(&db, all), "{kind}");
    }
    let csv = fs::read_to_string(dir.0.join("out.csv")).unwrap();
    assert_eq!(csv, "note,city\n\"a;=1+1\",Oslo\n\"a\t=1+1;b\",\"c;\"\"=1+1\"\"\"\n");

    let formulas = r#"[{"note":"=1+1"},{"note":"=HYPERLINK(\"x\")"},{"note":"@SUM(1)"}]"#;
    import(&db, &dir.file("more.json", formulas), "into notes").unwrap();
    let path = dir.0.join("formulas.xlsx");
    let export = Export {
        query: "notes".into(),
        params: Params::default(),
        zone: None,
        steps: Vec::new(),
        kind: FileKind::Excel,
    };
    export.run(&db.read().unwrap(), File::create(&path).unwrap(), |_| true).unwrap();
    let mut book = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
    let mut sheet = String::new();
    let mut part = book.by_name("xl/worksheets/sheet1.xml").unwrap();
    part.read_to_string(&mut sheet).unwrap();
    // A formula is an element `f`. The type `s` is a text from the list of texts.
    assert!(!sheet.contains("<f>") && !sheet.contains("<f "), "{sheet}");
    assert_eq!(sheet.matches("t=\"s\"").count(), 3 + 5 + 2, "{sheet}");
}

#[test]
fn a_query_with_steps_can_be_exported() {
    let dir = Dir::new("query");
    let db = dir.database();
    let csv = "name,city,total\nAnn,Oslo,5.50\nBo,Oslo,2.25\nCy,Rome,=9\n@SUM(A1),Rome,1\n";
    import(&db, &dir.file("a.csv", csv), "cast total to decimal or empty\ninto sales").unwrap();
    let mut params = Params::default();
    params.set("city", Value::Str("Rome".into()));
    params.set("at", Value::Timestamp("2025-12-31T20:00:00Z".parse().unwrap()));
    let steps = ["drop id", "set twice = total * 2", "rename name to customer"];
    let export = Export {
        query: "sales | where city = $city | select id, name, city, total, day = date($at)".into(),
        params,
        zone: Some(Zone::find("Asia/Tokyo").unwrap()),
        steps: steps.map(|step| Step::read(step).unwrap()).into(),
        kind: FileKind::Csv,
    };
    let path = dir.0.join("out.csv");
    export.run(&db.read().unwrap(), File::create(&path).unwrap(), |_| true).unwrap();
    let expected =
        "customer,city,total,day,twice\nCy,Rome,,2026-01-01,\n'@SUM(A1),Rome,1,2026-01-01,2\n";
    assert_eq!(fs::read_to_string(&path).unwrap(), expected);
}

/// One record of the old Excel format.
fn record(out: &mut Vec<u8>, kind: u16, data: &[&[u8]]) {
    let data = data.concat();
    out.extend(kind.to_le_bytes());
    out.extend((data.len() as u16).to_le_bytes());
    out.extend(data);
}

/// The records of an old workbook with one sheet: two texts above a date and a number.
fn old_workbook() -> Vec<u8> {
    let short = |n: u16| n.to_le_bytes();
    let cell = |row, column, format| [short(row), short(column), short(format)].concat();
    let mut start = Vec::new();
    record(&mut start, 0x0809, &[&short(0x0600), &short(5), &[0; 12]]);
    // Two cell formats: a general one, and number 14, which is a date.
    record(&mut start, 0x00e0, &[&[0; 20]]);
    record(&mut start, 0x00e0, &[&[0, 0, 14, 0], &[0; 16]]);
    let position = start.len() as u32 + 4 + 13 + 4;
    record(&mut start, 0x0085, &[&position.to_le_bytes(), &[0, 0, 5, 0], b"Sales"]);
    record(&mut start, 0x000a, &[]);
    record(&mut start, 0x0809, &[&short(0x0600), &short(0x10), &[0; 12]]);
    for (column, text) in ["Day", "Total"].into_iter().enumerate() {
        let cell = cell(0, column as u16, 0);
        record(&mut start, 0x0204, &[&cell, &short(text.len() as u16), &[0], text.as_bytes()]);
    }
    record(&mut start, 0x0203, &[&cell(1, 0, 1), &46_000_f64.to_le_bytes()]);
    record(&mut start, 0x0203, &[&cell(1, 1, 0), &12.5_f64.to_le_bytes()]);
    record(&mut start, 0x000a, &[]);
    start
}

#[test]
fn an_old_excel_file_can_be_read() {
    let dir = Dir::new("old");
    let mut file = cfb::CompoundFile::create(File::create(dir.0.join("a.xls")).unwrap()).unwrap();
    file.create_stream("/Workbook").unwrap().write_all(&old_workbook()).unwrap();
    file.flush().unwrap();
    let tabs = read_tabs(&dir.0.join("a.xls")).unwrap();
    assert_eq!(tabs[0].name, "Sales");
    let db = dir.database();
    import(&db, &tabs, "into sales").unwrap();
    assert_eq!(query(&db, "sales | select day, total"), ["2025-12-09 12.5"]);
}

#[test]
fn a_damaged_old_excel_file_is_an_error_and_not_a_panic() {
    let dir = Dir::new("old-damaged");
    let mut content = Vec::new();
    record(&mut content, 0x0809, &[&[0, 6, 5, 0], &[0; 12]]);
    // The list of texts has one text with extra data, and ends before it.
    record(&mut content, 0x00fc, &[&[0; 8], &[1, 0, 0x04]]);
    let mut file = cfb::CompoundFile::create(File::create(dir.0.join("a.xls")).unwrap()).unwrap();
    file.create_stream("/Workbook").unwrap().write_all(&content).unwrap();
    file.flush().unwrap();
    let error = read_tabs(&dir.0.join("a.xls")).unwrap_err().to_string();
    assert_eq!(error, "the Excel file cannot be read: it is damaged");
}

#[test]
fn a_column_with_two_index_lines_has_one_index() {
    let recipe = Recipe::read("index a\nindex b, a\ninto c").unwrap();
    assert_eq!(recipe.to_string(), "index a, b\ninto c\n");
    assert_eq!(Recipe::read(&recipe.to_string()).unwrap(), recipe);
}
