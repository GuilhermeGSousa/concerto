use concerto_lorewright::LoreQuery;

struct BadFile {
    contents: String,
    says: &'static str,
}

struct BadQuery {
    text: &'static str,
    offset: usize,
}

fn file(audience: &str, version: u32, notes: &str) -> String {
    format!(
        r#"{{"format": "concerto-lore", "version": {version}, "audience": "{audience}",
            "schema": {{"common": {{}}, "traits": {{}}}}, "notes": [{notes}]}}"#
    )
}

fn note(path: &str, link: &str) -> String {
    format!(
        r#"{{"name": "A", "path": "{path}", "traits": [], "tags": [],
            "fields": {{"home": [{{"link": "{link}"}}]}}, "text_links": [], "text": ""}}"#
    )
}

#[test]
fn a_file_or_a_query_that_makes_no_sense_is_refused_saying_where() {
    let twice = [note("A.md", "A.md"), note("A.md", "A.md")].join(",");
    let files = [
        BadFile {
            contents: "# Not JSON".into(),
            says: "expected value",
        },
        BadFile {
            contents: r#"{"format": "lorewright-export", "version": 1, "notes": []}"#.into(),
            says: "lorewright export concerto",
        },
        BadFile {
            contents: file("public", 2, ""),
            says: "version 2",
        },
        BadFile {
            contents: file("everyone", 1, ""),
            says: "everyone",
        },
        BadFile {
            contents: file("gm", 1, &twice),
            says: "A.md",
        },
        BadFile {
            contents: file("gm", 1, &note("A.md", "Gone.md")),
            says: "Gone.md",
        },
    ];
    let folder = tempfile::tempdir().unwrap();
    let source = folder.path().join("world.lore");
    for bad in &files {
        std::fs::write(&source, &bad.contents).unwrap();
        let error = format!("{:?}", crate::import(&source).unwrap_err());
        assert!(error.contains("MalformedSource"), "{error}");
        assert!(error.contains(bad.says), "{} not in {error}", bad.says);
    }

    let queries = [
        BadQuery {
            text: "",
            offset: 0,
        },
        BadQuery {
            text: "Settlement &&",
            offset: 13,
        },
        BadQuery {
            text: "(Settlement",
            offset: 11,
        },
        BadQuery {
            text: "name == 'Vel",
            offset: 8,
        },
        BadQuery {
            text: "é == $x",
            offset: 6,
        },
        BadQuery {
            text: "size in town",
            offset: 8,
        },
        BadQuery {
            text: "a.b.c == d",
            offset: 3,
        },
    ];
    for bad in &queries {
        let error = bad.text.parse::<LoreQuery>().unwrap_err();
        assert_eq!(error.offset(), bad.offset, "{}: {error}", bad.text);
    }
}
