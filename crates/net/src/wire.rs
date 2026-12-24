use concerto_foundation::assets::AssetId;

use crate::session::Refusal;
use crate::types::Fingerprint;

pub(crate) struct Writer(Vec<u8>);

impl Writer {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.0
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.0.push(value);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.0.extend_from_slice(&value.to_le_bytes());
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        self.u32(bytes.len() as u32);
        self.0.extend_from_slice(bytes);
    }

    pub(crate) fn option(&mut self, value: Option<u64>) {
        match value {
            Some(value) => {
                self.u8(1);
                self.u64(value);
            }
            None => self.u8(0),
        }
    }
}

pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    pub(crate) fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|bytes| bytes[0])
    }

    pub(crate) fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }

    pub(crate) fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    pub(crate) fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    pub(crate) fn bytes(&mut self) -> Option<&'a [u8]> {
        let length = self.u32()? as usize;
        self.take(length)
    }

    pub(crate) fn option(&mut self) -> Option<Option<u64>> {
        match self.u8()? {
            0 => Some(None),
            1 => Some(Some(self.u64()?)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Message {
    Join(Fingerprint),
    Welcome,
    Refused(Refusal),
    Spawn {
        id: u64,
        parent: Option<u64>,
        link: Option<AssetId>,
    },
    Bind {
        id: u64,
        link: u64,
        path: Vec<u64>,
    },
    LinkBound {
        link: u64,
    },
    Despawn {
        id: u64,
    },
    Insert {
        id: u64,
        kind: u16,
        value: Vec<u8>,
    },
    Remove {
        id: u64,
        kind: u16,
    },
    Own {
        id: u64,
    },
    Disown {
        id: u64,
    },
    Synced,
    Step(u32),
}

impl Message {
    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        match self {
            Message::Join(fingerprint) => {
                out.u8(0);
                out.u32(fingerprint.protocol);
                out.u64(fingerprint.types);
                out.u64(fingerprint.content);
            }
            Message::Welcome => out.u8(1),
            Message::Refused(refusal) => {
                out.u8(2);
                out.u8(refusal.code());
            }
            Message::Spawn { id, parent, link } => {
                out.u8(3);
                out.u64(*id);
                out.option(*parent);
                match link {
                    Some(link) => out.bytes(&link.to_bytes()),
                    None => out.bytes(&[]),
                }
            }
            Message::Bind { id, link, path } => {
                out.u8(4);
                out.u64(*id);
                out.u64(*link);
                out.u32(path.len() as u32);
                for node in path {
                    out.u64(*node);
                }
            }
            Message::LinkBound { link } => {
                out.u8(5);
                out.u64(*link);
            }
            Message::Despawn { id } => {
                out.u8(6);
                out.u64(*id);
            }
            Message::Insert { id, kind, value } => {
                out.u8(7);
                out.u64(*id);
                out.u16(*kind);
                out.bytes(value);
            }
            Message::Remove { id, kind } => {
                out.u8(8);
                out.u64(*id);
                out.u16(*kind);
            }
            Message::Own { id } => {
                out.u8(9);
                out.u64(*id);
            }
            Message::Disown { id } => {
                out.u8(10);
                out.u64(*id);
            }
            Message::Synced => out.u8(11),
            Message::Step(step) => {
                out.u8(12);
                out.u32(*step);
            }
        }
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut input = Reader::new(bytes);
        let message = match input.u8()? {
            0 => Message::Join(Fingerprint {
                protocol: input.u32()?,
                types: input.u64()?,
                content: input.u64()?,
            }),
            1 => Message::Welcome,
            2 => Message::Refused(Refusal::from_code(input.u8()?)?),
            3 => Message::Spawn {
                id: input.u64()?,
                parent: input.option()?,
                link: Self::link(input.bytes()?)?,
            },
            4 => Message::Bind {
                id: input.u64()?,
                link: input.u64()?,
                path: Self::path(&mut input)?,
            },
            5 => Message::LinkBound { link: input.u64()? },
            6 => Message::Despawn { id: input.u64()? },
            7 => Message::Insert {
                id: input.u64()?,
                kind: input.u16()?,
                value: input.bytes()?.to_vec(),
            },
            8 => Message::Remove {
                id: input.u64()?,
                kind: input.u16()?,
            },
            9 => Message::Own { id: input.u64()? },
            10 => Message::Disown { id: input.u64()? },
            11 => Message::Synced,
            12 => Message::Step(input.u32()?),
            _ => return None,
        };
        input.is_empty().then_some(message)
    }

    fn path(input: &mut Reader<'_>) -> Option<Vec<u64>> {
        let length = input.u32()? as usize;
        (0..length).map(|_| input.u64()).collect()
    }

    pub(crate) fn target(&self) -> Option<u64> {
        match self {
            Message::Despawn { id }
            | Message::Insert { id, .. }
            | Message::Remove { id, .. }
            | Message::Own { id }
            | Message::Disown { id } => Some(*id),
            _ => None,
        }
    }

    fn link(bytes: &[u8]) -> Option<Option<AssetId>> {
        match bytes.len() {
            0 => Some(None),
            16 => Some(Some(AssetId::from_bytes(bytes.try_into().ok()?))),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WireValue {
    pub(crate) id: u64,
    pub(crate) kind: u16,
    pub(crate) bytes: Vec<u8>,
}

impl WireValue {
    pub(crate) fn size(&self) -> usize {
        14 + self.bytes.len()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Update {
    pub(crate) step: u32,
    pub(crate) tick: u32,
    pub(crate) ack: Option<u32>,
    pub(crate) after: u32,
    pub(crate) part: u8,
    pub(crate) parts: u8,
    pub(crate) values: Vec<WireValue>,
}

impl Update {
    pub(crate) const HEADER: usize = 24;

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.u32(self.step);
        out.u32(self.tick);
        out.option(self.ack.map(u64::from));
        out.u32(self.after);
        out.u8(self.part);
        out.u8(self.parts);
        for value in &self.values {
            out.u64(value.id);
            out.u16(value.kind);
            out.bytes(&value.bytes);
        }
        out.finish()
    }

    pub(crate) fn decode(bytes: &[u8]) -> Option<Self> {
        let mut input = Reader::new(bytes);
        let mut update = Update {
            step: input.u32()?,
            tick: input.u32()?,
            ack: input.option()?.map(u32::try_from).transpose().ok()?,
            after: input.u32()?,
            part: input.u8()?,
            parts: input.u8()?,
            values: Vec::new(),
        };
        while !input.is_empty() {
            update.values.push(WireValue {
                id: input.u64()?,
                kind: input.u16()?,
                bytes: input.bytes()?.to_vec(),
            });
        }
        Some(update)
    }
}
