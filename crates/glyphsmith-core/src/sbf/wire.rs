//! A schema-less view of protobuf messages, used to rewrite fields whose wire type changed
//! between snowb versions before decoding them with the current schema.
//!
//! See <https://protobuf.dev/programming-guides/encoding/>.

use prost::DecodeError;
use prost::bytes::Buf;
use prost::encoding::{WireType, decode_key, decode_varint, encode_key, encode_varint};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WireError {
    #[error(transparent)]
    Decode(#[from] DecodeError),
    #[error("a field is longer than the remaining data")]
    Truncated,
    #[error("protobuf groups are not used by snowb files")]
    Group,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum WireValue {
    Varint(u64),
    Fixed64(u64),
    LengthDelimited(Vec<u8>),
    Fixed32(u32),
}

/// The fields of a message in the order they were encoded, repeated fields included.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct WireMessage {
    pub fields: Vec<(u32, WireValue)>,
}

impl WireMessage {
    pub fn decode(mut bytes: &[u8]) -> Result<Self, WireError> {
        let mut fields = Vec::new();

        while bytes.has_remaining() {
            let (number, wire_type) = decode_key(&mut bytes)?;
            let value = match wire_type {
                WireType::Varint => WireValue::Varint(decode_varint(&mut bytes)?),
                WireType::SixtyFourBit => WireValue::Fixed64(Self::take_fixed(&mut bytes, 8)?),
                WireType::ThirtyTwoBit => {
                    WireValue::Fixed32(Self::take_fixed(&mut bytes, 4)? as u32)
                }
                WireType::LengthDelimited => {
                    let length = decode_varint(&mut bytes)? as usize;

                    if bytes.remaining() < length {
                        return Err(WireError::Truncated);
                    }

                    let (content, rest) = bytes.split_at(length);
                    bytes = rest;
                    WireValue::LengthDelimited(content.to_vec())
                }
                WireType::StartGroup | WireType::EndGroup => {
                    return Err(WireError::Group);
                }
            };
            fields.push((number, value));
        }

        Ok(Self { fields })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();

        for (number, value) in &self.fields {
            match value {
                WireValue::Varint(value) => {
                    encode_key(*number, WireType::Varint, &mut bytes);
                    encode_varint(*value, &mut bytes);
                }
                WireValue::Fixed64(value) => {
                    encode_key(*number, WireType::SixtyFourBit, &mut bytes);
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                WireValue::Fixed32(value) => {
                    encode_key(*number, WireType::ThirtyTwoBit, &mut bytes);
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
                WireValue::LengthDelimited(content) => {
                    encode_key(*number, WireType::LengthDelimited, &mut bytes);
                    encode_varint(content.len() as u64, &mut bytes);
                    bytes.extend_from_slice(content);
                }
            }
        }

        bytes
    }

    /// Runs `update` on every occurrence of a nested message field.
    pub fn update_messages(
        &mut self,
        number: u32,
        mut update: impl FnMut(&mut WireMessage) -> Result<(), WireError>,
    ) -> Result<(), WireError> {
        for (field_number, value) in &mut self.fields {
            if *field_number != number {
                continue;
            }

            if let WireValue::LengthDelimited(content) = value {
                let mut message = WireMessage::decode(content)?;
                update(&mut message)?;
                *content = message.encode();
            }
        }

        Ok(())
    }

    /// Replaces every varint in a field with the 32-bit float `convert` returns for it.
    pub fn varint_to_float(&mut self, number: u32, convert: impl Fn(u64) -> f32) {
        for (field_number, value) in &mut self.fields {
            if *field_number == number
                && let WireValue::Varint(raw) = *value
            {
                *value = WireValue::Fixed32(convert(raw).to_bits());
            }
        }
    }

    fn take_fixed(bytes: &mut &[u8], width: usize) -> Result<u64, WireError> {
        if bytes.remaining() < width {
            return Err(WireError::Truncated);
        }

        let mut little_endian = [0u8; 8];
        bytes.copy_to_slice(&mut little_endian[..width]);

        Ok(u64::from_le_bytes(little_endian))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_every_wire_type() {
        let nested = WireMessage {
            fields: vec![(1, WireValue::Varint(7))],
        };
        let message = WireMessage {
            fields: vec![
                (1, WireValue::Varint(300)),
                (2, WireValue::Fixed64(u64::MAX)),
                (3, WireValue::LengthDelimited(nested.encode())),
                (4, WireValue::Fixed32(1.5f32.to_bits())),
                (3, WireValue::LengthDelimited(Vec::new())),
            ],
        };

        assert_eq!(WireMessage::decode(&message.encode()).unwrap(), message);
    }

    #[test]
    fn rejects_truncated_data() {
        assert!(WireMessage::decode(&[0x0a, 0x05, 0x01]).is_err());
    }
}
