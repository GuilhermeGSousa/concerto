use concerto_lorewright::LoreQuery;

struct Answer {
    query: &'static str,
    finds: &'static [&'static str],
}

const ANSWERS: &[Answer] = &[
    Answer {
        query: "Settlement",
        finds: &[
            "Extras/Vel",
            "Old/Vel",
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Last Orchard",
            "Places/Sedgeby",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "settlement",
        finds: &[
            "Extras/Oda Fenn",
            "Extras/Vel",
            "Old/Vel",
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Last Orchard",
            "Places/Sedgeby",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "rival_factions",
        finds: &[
            "Factions/Salt Company",
            "Factions/The Ebb",
            "Factions/Tidewardens",
        ],
    },
    Answer {
        query: "Settlement && size >= town",
        finds: &[
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "size < village",
        finds: &["Extras/Vel", "Places/Last Orchard"],
    },
    Answer {
        query: r#"size >= "Town""#,
        finds: &[
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "Settlement.size >= town",
        finds: &[
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "Character.size >= town",
        finds: &[],
    },
    Answer {
        query: "province == Greyfen",
        finds: &["Extras/Vel", "Places/Harrowmouth", "Places/Sedgeby"],
    },
    Answer {
        query: "friends == [[Old/Vel]]",
        finds: &["Extras/Oda Fenn"],
    },
    Answer {
        query: "location == Vel",
        finds: &["Extras/Oda Fenn"],
    },
    Answer {
        query: "location == [[Extras/Vel]]",
        finds: &[],
    },
    Answer {
        query: "friends in [[[Extras/Vel]], [[Old/Vel]]]",
        finds: &["Extras/Oda Fenn"],
    },
    Answer {
        query: "friends in [[[Old/Vel]], Linnet Quill]",
        finds: &["Extras/Oda Fenn", "People/Wren Marrin"],
    },
    Answer {
        query: "Character && friends != Vel",
        finds: &[
            "People/Bryn Marrin",
            "People/Corin Marrin",
            "People/Edda Marrin",
            "People/Hob Marrin",
            "People/Isolde Marrin",
            "People/Linnet Quill",
            "People/Perrin Marrin",
            "People/Tobias Quill",
            "People/Wren Marrin",
            "Story/The Heir",
        ],
    },
    Answer {
        query: "friends contains quill",
        finds: &["People/Wren Marrin"],
    },
    Answer {
        query: "friends == [[Nobody Yet]]",
        finds: &["Extras/Oda Fenn"],
    },
    Answer {
        query: r#"Settlement && controlled_by == """#,
        finds: &["Extras/Vel", "Old/Vel"],
    },
    Answer {
        query: r#"Settlement && controlled_by != """#,
        finds: &[
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Last Orchard",
            "Places/Sedgeby",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "status >= draft && Settlement",
        finds: &[
            "Extras/Vel",
            "Places/Carrow Top",
            "Places/Sedgeby",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "status < canon",
        finds: &[],
    },
    Answer {
        query: "population > 100",
        finds: &["Old/Vel"],
    },
    Answer {
        query: "population >= 40",
        finds: &["Extras/Vel", "Old/Vel"],
    },
    Answer {
        query: "location.province == [[Greyfen]]",
        finds: &[
            "History/The Drowning",
            "History/The Hanging of the Iron Gate",
            "History/The Hanging of the Long Gate",
            "People/Corin Marrin",
            "People/Edda Marrin",
            "People/Hob Marrin",
            "People/Isolde Marrin",
            "People/Perrin Marrin",
        ],
    },
    Answer {
        query: "location.links_in > 8",
        finds: &[
            "History/The Drowning",
            "History/The First Wall",
            "History/The Hanging of the Iron Gate",
            "History/The Hanging of the Long Gate",
            "People/Corin Marrin",
            "People/Hob Marrin",
            "People/Isolde Marrin",
            "People/Perrin Marrin",
        ],
    },
    Answer {
        query: "settlement.population > 50",
        finds: &["Old/Vel"],
    },
    Answer {
        query: "Settlement.population > 50",
        finds: &["Old/Vel"],
    },
    Answer {
        query: "affiliation.leadership == [[Isolde Marrin]]",
        finds: &[
            "Extras/Oda Fenn",
            "People/Hob Marrin",
            "People/Isolde Marrin",
            "People/Perrin Marrin",
        ],
    },
    Answer {
        query: "tags == salt",
        finds: &["Extras/Vel"],
    },
    Answer {
        query: "tags contains coarse",
        finds: &["Extras/Vel"],
    },
    Answer {
        query: "tag == salted",
        finds: &["Old/Vel"],
    },
    Answer {
        query: "links_in > 8",
        finds: &[
            "Factions/Salt Company",
            "Factions/Tidewardens",
            "History/The Drowning",
            "Places/Greyfen",
            "Places/Harrowmouth",
        ],
    },
    Answer {
        query: "links_in == 0",
        finds: &["Index", "Places/Sedge Water"],
    },
    Answer {
        query: "links_in in [1, 2] && Character",
        finds: &[
            "Extras/Oda Fenn",
            "People/Linnet Quill",
            "People/Perrin Marrin",
            "Story/The Heir",
        ],
    },
    Answer {
        query: "links_to == [[The Ebb]]",
        finds: &[
            "Extras/Oda Fenn",
            "Factions/Salt Company",
            "History/The Orchard Winter",
            "Index",
            "People/Bryn Marrin",
            "Places/Last Orchard",
            "Places/The Stray",
        ],
    },
    Answer {
        query: "links_to == The Ebb",
        finds: &[
            "Extras/Oda Fenn",
            "Factions/Salt Company",
            "History/The Orchard Winter",
            "Index",
            "People/Bryn Marrin",
            "Places/Last Orchard",
            "Places/The Stray",
        ],
    },
    Answer {
        query: "links_to != [[Harrowmouth]] && Settlement",
        finds: &[
            "Old/Vel",
            "Places/Carrow Top",
            "Places/Harrowmouth",
            "Places/Last Orchard",
            "Places/Sedgeby",
            "Places/Whitepans",
        ],
    },
    Answer {
        query: "linked_from == [[Extras/Vel]]",
        finds: &["Places/Greyfen", "Places/Harrowmouth", "Places/Sedgeby"],
    },
    Answer {
        query: "linked_from == Oda Fenn",
        finds: &[
            "Extras/Vel",
            "Factions/Salt Company",
            "Factions/The Ebb",
            "Factions/Tidewardens",
            "Old/Vel",
            "Story/The Heir",
        ],
    },
    Answer {
        query: "linked_from != [[Index]] && Faction",
        finds: &[],
    },
    Answer {
        query: "links contains [[Sedgeby]]",
        finds: &[
            "Extras/Vel",
            "History/The Drowning",
            "People/Edda Marrin",
            "Places/Sedge Water",
        ],
    },
    Answer {
        query: "Settlement && !links",
        finds: &["Old/Vel"],
    },
    Answer {
        query: "name == wren MARRIN",
        finds: &["People/Wren Marrin"],
    },
    Answer {
        query: "name == [[Old/Vel]]",
        finds: &["Extras/Vel", "Old/Vel"],
    },
    Answer {
        query: "path contains Extras",
        finds: &["Extras/Oda Fenn", "Extras/Vel"],
    },
    Answer {
        query: "traits == faction",
        finds: &[
            "Factions/Salt Company",
            "Factions/The Ebb",
            "Factions/Tidewardens",
        ],
    },
    Answer {
        query: "body contains huts",
        finds: &["Extras/Vel"],
    },
    Answer {
        query: "!settlement && !character && !event && !region",
        finds: &[
            "Factions/Salt Company",
            "Factions/The Ebb",
            "Factions/Tidewardens",
            "Handouts/A Letter from Wren",
            "History/The Age of Walls",
            "Index",
            "Places/River Carrow",
            "Places/Sedge Water",
            "Places/The Takings",
        ],
    },
    Answer {
        query: "not (Region or Faction) and size == city",
        finds: &["Places/Harrowmouth"],
    },
    Answer {
        query: "status in [stub, draft] && Region",
        finds: &["Places/The High Downs"],
    },
    Answer {
        query: "friends == [[Extras/Vel]] || date == 212 Stormgate 15",
        finds: &["Extras/Oda Fenn", "History/The Drowning"],
    },
    Answer {
        query: "Era && unknown_field != 3",
        finds: &["History/The Age of Walls"],
    },
    Answer {
        query: "friends < M",
        finds: &["People/Wren Marrin"],
    },
    Answer {
        query: "location.settlement",
        finds: &[
            "Extras/Oda Fenn",
            "History/The Drowning",
            "History/The Hanging of the Iron Gate",
            "History/The Hanging of the Long Gate",
            "History/The Salt Charter",
            "People/Bryn Marrin",
            "People/Corin Marrin",
            "People/Edda Marrin",
            "People/Hob Marrin",
            "People/Isolde Marrin",
            "People/Linnet Quill",
            "People/Perrin Marrin",
            "People/Tobias Quill",
            "People/Wren Marrin",
        ],
    },
];

struct Built {
    query: LoreQuery,
    text: &'static str,
}

fn built() -> Vec<Built> {
    vec![
        Built {
            query: LoreQuery::has_trait("settlement").and(LoreQuery::at_least("size", "town")),
            text: "Settlement && size >= town",
        },
        Built {
            query: LoreQuery::equals("location.province", "[[Greyfen]]"),
            text: "location.province == [[Greyfen]]",
        },
        Built {
            query: LoreQuery::has_field("location.size")
                .or(LoreQuery::equals("house", ""))
                .or(LoreQuery::one_of("status", ["stub", "draft"]))
                .and(LoreQuery::not_equals("name", "Vel").negate()),
            text: r#"(location.size || house == "" || status in [stub, draft]) && !(name != Vel)"#,
        },
        Built {
            query: LoreQuery::more_than("population", 40)
                .or(LoreQuery::less_than("born", 200))
                .or(LoreQuery::at_most("links_in", 3))
                .or(LoreQuery::contains("body", "sea wall")),
            text: "population > 40 or born < 200 or links_in <= 3 or body contains sea wall",
        },
    ]
}

#[test]
fn a_query_finds_what_lorewright_finds_and_a_built_one_equals_its_text() {
    crate::with_saltreach(|lore| {
        for answer in ANSWERS {
            let query: LoreQuery = answer.query.parse().unwrap();
            let found: Vec<&str> = lore
                .query(&query)
                .map(|note| note.path().trim_end_matches(".md"))
                .collect();
            assert_eq!(found, answer.finds, "{}", answer.query);
        }
    });
    for built in built() {
        assert_eq!(built.query, built.text.parse().unwrap(), "{}", built.text);
    }
}
