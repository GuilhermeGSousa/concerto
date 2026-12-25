use std::cmp::Ordering;
use std::collections::HashSet;

use crate::database::{LoreDatabase, LoreEnum, LoreNote, folded};
use crate::query::{Check, Expr, FieldTest, LoreQuery, Op, Operand};

impl Expr {
    fn needed_trait(&self) -> Option<&str> {
        match self {
            Self::Trait(name) => Some(name),
            Self::And(a, b) => a.needed_trait().or_else(|| b.needed_trait()),
            _ => None,
        }
    }
}

impl Op {
    fn compares(self, order: Option<&LoreEnum>, a: &str, b: &str) -> bool {
        let rank = |value| order?.rank(value);
        if let (Some(a), Some(b)) = (rank(a), rank(b)) {
            return self.accepts(Some(a.cmp(&b)));
        }
        if let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>()) {
            return self.accepts(a.partial_cmp(&b));
        }
        self.accepts(Some(a.cmp(b)))
    }

    fn accepts(self, ordering: Option<Ordering>) -> bool {
        match self {
            Self::Lt => ordering == Some(Ordering::Less),
            Self::Le => ordering != Some(Ordering::Greater),
            Self::Gt => ordering == Some(Ordering::Greater),
            Self::Ge => ordering != Some(Ordering::Less),
            Self::Eq | Self::Contains | Self::In => ordering == Some(Ordering::Equal),
            Self::Ne => ordering != Some(Ordering::Equal),
        }
    }

    fn names_a_value(self) -> bool {
        matches!(self, Self::Eq | Self::Ne | Self::Contains | Self::In)
    }
}

impl LoreDatabase {
    pub(crate) fn select(&self, query: &LoreQuery) -> Vec<usize> {
        let among = match query.expr.needed_trait() {
            Some(name) => self.index.traits.get(name).cloned().unwrap_or_default(),
            None => (0..self.notes.len()).collect(),
        };
        self.pick(&query.expr, among)
    }

    fn at(&self, index: usize) -> LoreNote<'_> {
        LoreNote { lore: self, index }
    }

    fn pick(&self, expr: &Expr, mut among: Vec<usize>) -> Vec<usize> {
        match expr {
            Expr::And(a, b) => self.pick(b, self.pick(a, among)),
            Expr::Or(a, b) => {
                let mut found = self.pick(a, among.clone());
                among.retain(|i| found.binary_search(i).is_err());
                found.extend(self.pick(b, among));
                found.sort_unstable();
                found
            }
            Expr::Not(a) => {
                let found = self.pick(a, among.clone());
                among.retain(|i| found.binary_search(i).is_err());
                among
            }
            Expr::Trait(name) => {
                among.retain(|&i| self.at(i).has_trait(name));
                among
            }
            Expr::Word(name) => {
                let having = self.check(name, &Check::Present, among.clone());
                among.retain(|i| self.at(*i).has_trait(name) || having.binary_search(i).is_ok());
                among
            }
            Expr::Field(test) => self.pick_by_field(test, among),
        }
    }

    fn pick_by_field(&self, test: &FieldTest, mut among: Vec<usize>) -> Vec<usize> {
        let Some(head) = &test.head else {
            return self.check(&test.field, &test.check, among);
        };
        let name = folded(head);
        let is_trait = self.index.traits.contains_key(&name);
        let is_field = self.index.fields.contains(&name);
        let of_trait = |mut among: Vec<usize>| {
            among.retain(|&i| self.at(i).has_trait(&name));
            self.check(&test.field, &test.check, among)
        };
        if !is_field || (is_trait && head.starts_with(char::is_uppercase)) {
            return of_trait(among);
        }
        let everything = (0..self.notes.len()).collect();
        let passing: HashSet<usize> = match test.check {
            Check::Present => self.pick(&Expr::Word(test.field.clone()), everything),
            Check::Compare { .. } => self.check(&test.field, &test.check, everything),
        }
        .into_iter()
        .collect();
        let own = match is_trait {
            true => of_trait(among.clone()),
            false => Vec::new(),
        };
        among.retain(|&i| {
            own.binary_search(&i).is_ok()
                || self
                    .at(i)
                    .links(&name)
                    .any(|to| passing.contains(&to.index))
        });
        among
    }

    fn check(&self, field: &str, check: &Check, mut among: Vec<usize>) -> Vec<usize> {
        let built_in = !self.index.fields.contains(field);
        match (field, check) {
            ("links_in", _) if built_in => {
                among.retain(|&i| check.passes_count(self.index.linked_from[i].len()));
            }
            ("linked_from", Check::Present) if built_in => {
                among.retain(|&i| !self.index.linked_from[i].is_empty());
            }
            ("linked_from", Check::Compare { op, values }) if built_in => {
                let from: HashSet<usize> = values
                    .iter()
                    .filter_map(|value| self.resolve(value.link.as_ref().unwrap_or(&value.text)))
                    .collect();
                among.retain(|&i| {
                    let linked = self.index.linked_from[i].iter().any(|j| from.contains(j));
                    linked != (*op == Op::Ne)
                });
            }
            (_, Check::Present) => {
                among.retain(|&i| self.at(i).query_values(field).iter().any(|v| !v.is_empty()));
            }
            (_, Check::Compare { op, values }) => {
                match self.linked_notes(field, *op, values, built_in) {
                    Some(wanted) => among.retain(|&i| {
                        let mut links = self.at(i).query_links(field);
                        links.any(|to| wanted.contains(&to)) != (*op == Op::Ne)
                    }),
                    None => among.retain(|&i| self.at(i).passes(field, *op, values)),
                }
            }
        }
        among
    }

    fn linked_notes(
        &self,
        field: &str,
        op: Op,
        values: &[Operand],
        built_in: bool,
    ) -> Option<Vec<usize>> {
        let mut links = values.iter().filter_map(|value| value.link.as_ref());
        let by_note = match built_in {
            true => field == "links_to",
            false => links.any(|link| link.contains('/')),
        };
        if !by_note || !op.names_a_value() {
            return None;
        }
        values
            .iter()
            .map(|value| self.resolve(value.link.as_ref()?))
            .collect()
    }

    fn order_of(&self, note: LoreNote, field: &str) -> Option<&LoreEnum> {
        note.traits().find_map(|name| {
            let kind = self.traits.iter().find(|kind| kind.name == name)?;
            kind.enums.iter().find(|order| order.field == field)
        })
    }
}

impl Check {
    fn passes_count(&self, count: usize) -> bool {
        match self {
            Self::Present => count > 0,
            Self::Compare { op, values } => values
                .iter()
                .filter_map(|value| value.name.parse::<usize>().ok())
                .any(|wanted| op.accepts(Some(count.cmp(&wanted)))),
        }
    }
}

impl<'a> LoreNote<'a> {
    fn query_values(&self, field: &str) -> Vec<&'a str> {
        match field {
            "name" => vec![self.name()],
            "path" => vec![self.path()],
            "body" => vec![self.text()],
            "traits" | "components" => self.traits().collect(),
            "tags" | "tag" => self.tags().collect(),
            "links" => self.text_links().map(|to| to.name()).collect(),
            "links_to" if self.stored().field(field).is_empty() => {
                let lore = self.lore;
                let links = self.stored().links_out();
                links.map(|to| lore.notes[to].name.as_str()).collect()
            }
            _ => self.values(field).collect(),
        }
    }

    fn query_links(&self, field: &str) -> Box<dyn Iterator<Item = usize> + 'a> {
        match field {
            "links" => Box::new(self.text_links().map(|to| to.index)),
            "links_to" if self.stored().field(field).is_empty() => {
                Box::new(self.stored().links_out())
            }
            _ => Box::new(self.links(field).map(|to| to.index)),
        }
    }

    fn passes(&self, field: &str, op: Op, values: &[Operand]) -> bool {
        let own: Vec<String> = self.query_values(field).into_iter().map(folded).collect();
        let is_tag = matches!(field, "tags" | "tag");
        let any = |test: &dyn Fn(&str, &Operand) -> bool| {
            values
                .iter()
                .any(|value| own.iter().any(|own| test(own.trim(), value)))
        };
        let empty = values.iter().all(|value| value.name.is_empty()) && !values.is_empty();
        match op {
            Op::Eq if empty => !own.iter().any(|own| !own.trim().is_empty()),
            Op::Ne if empty => own.iter().any(|own| !own.trim().is_empty()),
            Op::Eq if is_tag => any(&|own, value| {
                own.strip_prefix(value.name.as_str())
                    .is_some_and(|nested| nested.is_empty() || nested.starts_with('/'))
            }),
            Op::Contains if is_tag => any(&|own, value| {
                let whole = format!("/{}/", value.name.trim_matches(['#', '/']));
                format!("/{own}/").contains(&whole)
            }),
            Op::Eq | Op::In => any(&|own, value| own == value.name),
            Op::Ne => !any(&|own, value| own == value.name),
            Op::Contains => any(&|own, value| own.contains(&value.name)),
            Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                let order = self.lore.order_of(*self, field);
                any(&|own, value| op.compares(order, own, &value.name))
            }
        }
    }
}
