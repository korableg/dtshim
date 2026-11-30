//! Blocking framing for the wire format defined by [`dtshim_core::codec`].

use std::io::{self, ErrorKind, Read, Write};

use dtshim_core::{
    codec::{MAX_PAYLOAD_LEN, decode_payload, encode_payload},
    model::Message,
};

const HEADER_LEN: usize = size_of::<u32>();

/// Read one message, returning `None` at EOF between frames.
///
/// # Errors
///
/// Returns an error for incomplete frames, invalid Postcard data, payloads
/// larger than 8 MiB, and other read failures.
pub(crate) fn read_message(reader: &mut impl Read) -> io::Result<Option<Message>> {
    let mut header = [0; HEADER_LEN];
    loop {
        match reader.read(&mut header) {
            Ok(0) => return Ok(None),
            Ok(n) => {
                reader.read_exact(&mut header[n..])?;
                break;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }

    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_PAYLOAD_LEN {
        return Err(io::Error::new(ErrorKind::InvalidData, "frame size too big"));
    }

    let mut payload = vec![0; len];
    reader.read_exact(&mut payload)?;
    decode_payload(&payload).map(Some)
}

/// Write one message without flushing the writer.
///
/// # Errors
///
/// Returns an error if Postcard serialization fails, the serialized payload
/// exceeds 8 MiB, or writing the frame fails.
pub(crate) fn write_message(writer: &mut impl Write, message: &Message) -> io::Result<()> {
    let mut payload = encode_payload(message, vec![0; HEADER_LEN])?;
    let len = payload.len() - HEADER_LEN;
    if len > MAX_PAYLOAD_LEN {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "payload size too big",
        ));
    }
    payload[..HEADER_LEN].copy_from_slice(&(len as u32).to_be_bytes());
    writer.write_all(&payload)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FragmentedReader<'a> {
        data: &'a [u8],
        interrupted: bool,
    }

    impl Read for FragmentedReader<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.interrupted = !self.interrupted;
            if self.interrupted {
                return Err(ErrorKind::Interrupted.into());
            }
            let len = buffer.len().min(1);
            self.data.read(&mut buffer[..len])
        }
    }

    #[test]
    fn blocking_reader_handles_short_and_interrupted_reads() {
        let mut reader = FragmentedReader {
            data: &[0, 0, 0, 2, 4, 0, 0, 0, 0, 2, 4, 14],
            interrupted: false,
        };
        assert!(matches!(
            read_message(&mut reader).unwrap(),
            Some(Message::Code(0))
        ));
        assert!(matches!(
            read_message(&mut reader).unwrap(),
            Some(Message::Code(7))
        ));
        assert!(read_message(&mut reader).unwrap().is_none());
    }

    #[test]
    fn blocking_reader_rejects_malformed_truncated_and_oversized_frames() {
        for (bytes, kind) in [
            (&[0, 0, 0, 0][..], ErrorKind::InvalidData),
            (&[0, 0, 0, 1, 255][..], ErrorKind::InvalidData),
            (&[0, 0, 0, 1, 4][..], ErrorKind::InvalidData),
            (&[0, 0][..], ErrorKind::UnexpectedEof),
            (&[0, 0, 0, 2][..], ErrorKind::UnexpectedEof),
            (&[0, 0, 0, 2, 4][..], ErrorKind::UnexpectedEof),
            (&[0, 128, 0, 1][..], ErrorKind::InvalidData),
            (&[255, 255, 255, 255][..], ErrorKind::InvalidData),
        ] {
            let mut input = bytes;
            assert_eq!(
                read_message(&mut input).unwrap_err().kind(),
                kind,
                "{bytes:?}"
            );
        }
    }

    // The daemon's codec tests pin the same twelve bytes: the two framing
    // implementations share no code, only this format.
    #[test]
    fn blocking_writer_prefixes_payloads_with_a_big_endian_length() {
        let mut bytes = Vec::new();
        write_message(&mut bytes, &Message::Code(0)).unwrap();
        write_message(&mut bytes, &Message::Code(7)).unwrap();
        assert_eq!(bytes, [0, 0, 0, 2, 4, 0, 0, 0, 0, 2, 4, 14]);
    }

    #[test]
    fn blocking_writer_rejects_oversized_frames_before_writing() {
        let mut bytes = Vec::new();
        let message = Message::Stdout(vec![0; MAX_PAYLOAD_LEN]);
        let error = write_message(&mut bytes, &message).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(bytes.is_empty());
    }
}
