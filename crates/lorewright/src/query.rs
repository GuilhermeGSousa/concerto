use crate::database::folded;

/// A question to ask a [`LoreDatabase`](crate::LoreDatabase): which notes pass these tests.
///
/// Build one from its constructors, joined with [`and`](Self::and), [`or`](Self::or) and
/// [`negate`](Self::negate), or parse Lorewright's query text, so that a query which works in
/// Lorewright works here. Both give equal queries. Parse a text once and keep the query.
///
/// Where a constructor takes a `field`, it may be one the writer made, a built-in one (`name`,
/// `path`, `traits`, `tags`, `body`, `links`, `links_to`, `links_in` or `linked_from`), or one of the
/// note another field links to, `location.province`. A field with several values passes when any
/// one of them does. A value may name a note as a link, `[[Old/Vel]]`, which tells notes of one
/// name apart.
///
/// # Examples
///
/// ```
/// use concerto_lorewright::LoreQuery;
///
/// let built = LoreQuery::has_trait("settlement").and(LoreQuery::at_least("size", "town"));
/// let parsed: LoreQuery = "Settlement && size >= town".parse()?;
/// assert_eq!(built, parsed);
/// # Ok::<(), concerto_lorewright::LoreQueryError>(())
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct LoreQuery {
    pub(crate) expr: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Not(Box<Expr>),
    Trait(String),
    Word(String),
    Field(FieldTest),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FieldTest {
    pub(crate) head: Option<String>,
    pub(crate) field: String,
    pub(crate) check: Check,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Check {
    Present,
    Compare { op: Op, values: Vec<Operand> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Contains,
    In,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Operand {
    pub(crate) text: String,
    pub(crate) name: String,
    pub(crate) link: Option<String>,
}

impl Operand {
    pub(crate) fn new(text: &str) -> Self {
        let text = text.trim();
        let link = text
            .split_once("[[")
            .and_then(|(_, rest)| rest.split_once("]]"))
            .and_then(|(inner, _)| inner.split(['|', '#', '^']).next())
            .map(|target| target.trim().to_string());
        let name = link
            .as_deref()
            .map_or(text, |link| link.rsplit('/').next().unwrap_or(link).trim());
        Self {
            name: folded(name),
            text: text.to_string(),
            link,
        }
    }
}

impl FieldTest {
    fn query(field: &str, check: Check) -> LoreQuery {
        let (head, field) = match field.split_once('.') {
            Some((head, field)) => (Some(head.to_string()), field),
            None => (None, field),
        };
        LoreQuery {
            expr: Expr::Field(Self {
                head,
                field: field.to_lowercase(),
                check,
            }),
        }
    }

    fn one(field: &str, op: Op, value: impl ToString) -> LoreQuery {
        let values = vec![Operand::new(&value.to_string())];
        Self::query(field, Check::Compare { op, values })
    }
}

impl LoreQuery {
    /// Notes with the trait `name`.
    pub fn has_trait(name: &str) -> Self {
        Self {
            expr: Expr::Trait(folded(name)),
        }
    }

    /// Notes where `field` has a value.
    pub fn has_field(field: &str) -> Self {
        FieldTest::query(field, Check::Present)
    }

    /// Notes where `field` is `value`; an empty `value` finds notes without one.
    pub fn equals(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Eq, value)
    }

    /// Notes where no value of `field` is `value`, those without the field included.
    pub fn not_equals(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Ne, value)
    }

    /// Notes where `field` comes before `value`; see [`at_least`](Self::at_least) for the order.
    pub fn less_than(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Lt, value)
    }

    /// Notes where `field` is `value` or comes before it; see [`at_least`](Self::at_least) for the order.
    pub fn at_most(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Le, value)
    }

    /// Notes where `field` comes after `value`; see [`at_least`](Self::at_least) for the order.
    pub fn more_than(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Gt, value)
    }

    /// Notes where `field` is `value` or comes after it.
    ///
    /// Values go in the order the writer listed them for a trait's field, such as hamlet, village,
    /// town, city; as numbers where both are; and otherwise by the alphabet.
    pub fn at_least(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Ge, value)
    }

    /// Notes where a value of `field` has `value` somewhere in it. A tag is matched by whole words.
    pub fn contains(field: &str, value: impl ToString) -> Self {
        FieldTest::one(field, Op::Contains, value)
    }

    /// Notes where `field` is one of `values`.
    pub fn one_of<V: ToString>(field: &str, values: impl IntoIterator<Item = V>) -> Self {
        let values = values
            .into_iter()
            .map(|value| Operand::new(&value.to_string()))
            .collect();
        FieldTest::query(field, Check::Compare { op: Op::In, values })
    }

    /// Notes that pass both this query and `other`.
    pub fn and(self, other: Self) -> Self {
        Self {
            expr: Expr::And(Box::new(self.expr), Box::new(other.expr)),
        }
    }

    /// Notes that pass this query, `other`, or both.
    pub fn or(self, other: Self) -> Self {
        Self {
            expr: Expr::Or(Box::new(self.expr), Box::new(other.expr)),
        }
    }

    /// Notes that do not pass this query.
    pub fn negate(self) -> Self {
        Self {
            expr: Expr::Not(Box::new(self.expr)),
        }
    }
}
