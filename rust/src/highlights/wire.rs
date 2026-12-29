//! Only the protobuf wire types used by MessageBus and SDKIPC.
//! Length-delimited fields borrow the frame, including any game art.
use std::io::{ErrorKind::InvalidData, Result};

fn varint(input: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (&byte, rest) = input.split_first().ok_or(InvalidData)?;
        *input = rest;
        if shift == 63 && byte > 1 {
            return Err(InvalidData.into());
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    Err(InvalidData.into())
}

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

pub struct Fields<'a>(Vec<(u32, Value<'a>)>);

impl<'a> Fields<'a> {
    pub fn parse(mut input: &'a [u8]) -> Result<Self> {
        let mut fields = Vec::new();
        while !input.is_empty() {
            let key = u32::try_from(varint(&mut input)?).map_err(|_| InvalidData)?;
            if key < 8 || fields.len() >= 1024 {
                return Err(InvalidData.into());
            }
            let value = match key & 7 {
                0 => Value::Number(varint(&mut input)?),
                2 => {
                    let len = usize::try_from(varint(&mut input)?).map_err(|_| InvalidData)?;
                    Value::Bytes(input.split_off(..len).ok_or(InvalidData)?)
                }
                1 | 5 => {
                    let len = if key & 7 == 1 { 8 } else { 4 };
                    input = input.get(len..).ok_or(InvalidData)?;
                    continue;
                }
                _ => return Err(InvalidData.into()),
            };
            fields.push((key >> 3, value));
        }
        Ok(Self(fields))
    }

    pub fn num(&self, tag: u32) -> Option<u64> {
        self.0.iter().rev().find_map(|(n, v)| match v {
            Value::Number(x) if *n == tag => Some(*x),
            _ => None,
        })
    }

    pub fn all(&self, tag: u32) -> impl DoubleEndedIterator<Item = &'a [u8]> + '_ {
        self.0.iter().filter_map(move |(n, v)| match v {
            Value::Bytes(x) if *n == tag => Some(*x),
            _ => None,
        })
    }

    pub fn get(&self, tag: u32) -> Option<&'a [u8]> {
        self.all(tag).next_back()
    }

    pub fn text(&self, tag: u32) -> Result<&'a str> {
        let bytes = self
            .get(tag)
            .filter(|b| (1..=256).contains(&b.len()))
            .ok_or(InvalidData)?;
        str::from_utf8(bytes).map_err(|_| InvalidData.into())
    }

    pub fn scopes(&self, tag: u32) -> Result<Vec<u64>> {
        let mut scopes = Vec::new();
        for (_, value) in self.0.iter().filter(|(n, _)| *n == tag) {
            match value {
                Value::Number(x) => scopes.push(*x),
                &Value::Bytes(mut data) => {
                    while !data.is_empty() && scopes.len() <= 32 {
                        scopes.push(varint(&mut data)?);
                    }
                }
            }
            if scopes.len() > 32 {
                return Err(InvalidData.into());
            }
        }
        Ok(scopes)
    }
}

#[derive(Default)]
pub struct Msg(pub Vec<u8>);

impl AsRef<[u8]> for Msg {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Msg {
    fn push(&mut self, mut n: u64) {
        while n >= 128 {
            self.0.push(n as u8 | 128);
            n >>= 7;
        }
        self.0.push(n as u8);
    }

    pub fn num(mut self, tag: u32, n: u64) -> Self {
        self.push(u64::from(tag) << 3);
        self.push(n);
        self
    }

    pub fn put(mut self, tag: u32, data: impl AsRef<[u8]>) -> Self {
        let bytes = data.as_ref();
        self.push((u64::from(tag) << 3) | 2);
        self.push(bytes.len() as u64);
        self.0.extend_from_slice(bytes);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_tags_lengths_and_varints_fail_closed() {
        for bad in [
            &[0, 0][..],
            &[11],
            &[10, 2, 1],
            &[8, 128],
            &[8, 255, 255, 255, 255, 255, 255, 255, 255, 255, 2],
            &[9, 1],
            &[13, 2],
        ] {
            assert!(Fields::parse(bad).is_err());
        }
        let packed = Msg::default().num(6, 1).put(6, [2, 3]).num(7, u64::MAX);
        let msg = Fields::parse(&packed.0).unwrap();
        assert_eq!(msg.scopes(6).unwrap(), [1, 2, 3]);
        assert_eq!(msg.num(7), Some(u64::MAX));
        assert!(Fields::parse(&[8, 1].repeat(1025)).is_err());
    }
}
