//! Rynk's encodings: COBS framing around postcard, serde's compact binary format.

use crate::protocols::DeviceError;

/// COBS-encodes `data` and appends the 0x00 delimiter.
pub fn cobs_encode(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0];
    let mut code_index = 0;
    let mut code = 1u8;
    for &byte in data {
        if code == 0xff {
            out[code_index] = code;
            code_index = out.len();
            out.push(0);
            code = 1;
        }
        if byte == 0 {
            out[code_index] = code;
            code_index = out.len();
            out.push(0);
            code = 1;
        } else {
            out.push(byte);
            code += 1;
        }
    }
    out[code_index] = code;
    out.push(0);
    out
}

/// Decodes one COBS frame, given without its delimiter. `None` when it is malformed.
pub fn cobs_decode(frame: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(frame.len());
    let mut rest = frame;
    while let Some((&code, tail)) = rest.split_first() {
        let run = usize::from(code).checked_sub(1)?;
        out.extend_from_slice(tail.get(..run)?);
        rest = &tail[run..];
        if code != 0xff && !rest.is_empty() {
            out.push(0);
        }
    }
    Some(out)
}

/// Encodes an integer the way postcard does (LEB128).
pub fn varint(mut value: usize) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

/// Reads postcard: `u8` and `f32` raw, wider integers and enum tags as LEB128.
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self(data)
    }

    pub fn bytes(&mut self, count: usize) -> Result<&'a [u8], DeviceError> {
        let taken = self
            .0
            .get(..count)
            .ok_or_else(|| DeviceError::Protocol("Rynk message ended early".to_string()))?;
        self.0 = &self.0[count..];
        Ok(taken)
    }

    pub fn u8(&mut self) -> Result<u8, DeviceError> {
        Ok(self.bytes(1)?[0])
    }

    pub fn bool(&mut self) -> Result<bool, DeviceError> {
        Ok(self.u8()? != 0)
    }

    /// Reads an integer. Wide enough for the u64 timing profiles, whose value is not needed.
    pub fn varint(&mut self) -> Result<usize, DeviceError> {
        let mut value = 0u64;
        for shift in (0..70).step_by(7) {
            let byte = self.u8()?;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value as usize);
            }
        }
        Err(DeviceError::Protocol(
            "Rynk integer is too long".to_string(),
        ))
    }

    pub fn f32(&mut self) -> Result<f32, DeviceError> {
        let bytes = self.bytes(4)?;
        Ok(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub fn string(&mut self) -> Result<String, DeviceError> {
        let length = self.varint()?;
        Ok(String::from_utf8_lossy(self.bytes(length)?).into_owned())
    }

    /// Reads a length-prefixed sequence.
    pub fn list<T>(
        &mut self,
        mut item: impl FnMut(&mut Self) -> Result<T, DeviceError>,
    ) -> Result<Vec<T>, DeviceError> {
        let count = self.varint()?;
        (0..count).map(|_| item(self)).collect()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cobs_matches_rmk_frames() {
        // From rmk-types' wire_frames.snap: GetMatrixState request and reply [0x05, 0x00, 0x20].
        for (plain, wire) in [
            (&[0x02, 0x08, 0x01][..], &[4, 2, 8, 1, 0][..]),
            (
                &[0x02, 0x08, 0x01, 0x00, 0x03, 0x05, 0x00, 0x20],
                &[4, 2, 8, 1, 3, 3, 5, 2, 0x20, 0],
            ),
        ] {
            assert_eq!(cobs_encode(plain), wire);
            assert_eq!(cobs_decode(&wire[..wire.len() - 1]).unwrap(), plain);
        }
    }

    #[test]
    fn cobs_handles_long_runs_without_a_zero() {
        for length in [253, 254, 255, 600] {
            let mut data = vec![7; length];
            data.extend([0, 1]);
            let wire = cobs_encode(&data);
            assert_eq!(wire.iter().position(|&b| b == 0), Some(wire.len() - 1));
            assert_eq!(cobs_decode(&wire[..wire.len() - 1]).unwrap(), data);
        }
    }

    #[test]
    fn malformed_input_is_rejected() {
        assert_eq!(cobs_decode(&[5, 1]), None);
        assert_eq!(cobs_decode(&[1, 0]), None);
        assert!(Reader::new(&[0xff; 12]).varint().is_err());
        assert!(Reader::new(&[3, b'a']).string().is_err());
    }

    #[test]
    fn varint_round_trips() {
        assert_eq!(varint(256), [0x80, 0x02]);
        for value in [0, 127, 128, 300, 70_000] {
            assert_eq!(Reader::new(&varint(value)).varint().unwrap(), value);
        }
    }
}
