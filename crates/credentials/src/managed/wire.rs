//! Only non-secret metadata crosses this interface.
use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

const MAX_FRAME: usize = 32 * 1024;

pub fn send(writer: &mut impl Write, value: &impl Serialize) -> io::Result<()> {
    let body = serde_json::to_vec(value)?;
    if body.len() > MAX_FRAME {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    writer.write_all(&(body.len() as u32).to_be_bytes())?;
    writer.write_all(&body)
}

pub fn read<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    reader.read_exact(&mut length)?;
    let n = u32::from_be_bytes(length) as usize;
    if n == 0 || n > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut buf = vec![0; n];
    reader.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuse_oversized_or_incomplete_frames_before_deserialization() {
        for bytes in [&[0xff; 4][..], &[0, 0, 0, 3, b'1'], &[0, 0, 0, 0]] {
            assert!(read::<u8>(&mut &bytes[..]).is_err());
        }
        let mut tx = vec![];
        assert!(send(&mut tx, &"x".repeat(MAX_FRAME)).is_err());
        assert!(tx.is_empty());
    }
}
